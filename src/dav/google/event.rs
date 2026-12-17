use super::*;
use std::ffi::{CString, c_char};
use time::{
    Date, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};

unsafe extern "C" {
    fn rustbird_google_zone_at(zone: *const c_char, instant: i64) -> i32;
}
fn stamp(dt: OffsetDateTime) -> Result<String> {
    Ok(dt.format(format_description!(
        "[year][month][day]T[hour][minute][second]"
    ))?)
}
fn date_line(key: &str, v: &Value) -> Result<String> {
    if let Some(day) = v["date"].as_str() {
        let day = Date::parse(day, format_description!("[year]-[month]-[day]"))?;
        return Ok(format!(
            "{key};VALUE=DATE:{}",
            day.format(format_description!("[year][month][day]"))?
        ));
    }
    let at = OffsetDateTime::parse(required(v, "dateTime")?, &Rfc3339)?;
    let zone = field(v, "timeZone");
    if zone.is_empty() || matches!(zone, "UTC" | "Etc/UTC" | "GMT") {
        return Ok(format!("{key}:{}Z", stamp(at.to_offset(UtcOffset::UTC))?));
    }
    if zone.len() > 128
        || !zone
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-+".contains(&c))
    {
        return Err(INVALID.into());
    }
    let id = CString::new(zone)?;
    // SAFETY: Qt reads the NUL-terminated zone identifier during this call.
    let seconds = unsafe { rustbird_google_zone_at(id.as_ptr(), at.unix_timestamp()) };
    let local = stamp(at.to_offset(UtcOffset::from_whole_seconds(seconds)?))?;
    if agenda::zone_offset(zone, &local)? != seconds {
        return Err("Hora local ambigua".into());
    }
    Ok(format!("{key};TZID={zone}:{local}"))
}
pub(super) fn ics(item: &Value, uid: &str) -> Result<String> {
    if item["excluded"] == true
        || item.get("recurringEventId").is_some()
        || item["attendees"].as_array().is_some_and(|a| !a.is_empty())
        || item["attendeesOmitted"] == true
        || item["locked"] == true
        || !matches!(field(item, "eventType"), "" | "default")
        || !matches!(field(item, "status"), "confirmed" | "tentative")
    {
        return Err("Evento no compatible".into());
    }
    let mut body = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{}\r\nSUMMARY:{}\r\n",
        escape(uid),
        escape(required(item, "summary")?)
    );
    for (key, field_name) in [("DTSTART", "start"), ("DTEND", "end")] {
        body += &date_line(key, &item[field_name])?;
        body += "\r\n";
    }
    for (name, k) in [("LOCATION", "location"), ("DESCRIPTION", "description")] {
        if let Some(text) = item[k].as_str() {
            body += &format!("{name}:{}\r\n", escape(text));
        }
    }
    if let Some(rules) = item.get("recurrence") {
        for r in rules.as_array().ok_or(INVALID)? {
            let rule = r.as_str().ok_or(INVALID)?;
            if !rule.starts_with("RRULE:") || rule.chars().any(char::is_control) {
                return Err(INVALID.into());
            }
            body += rule;
            body += "\r\n";
        }
    }
    if let Some(overrides) = item["reminders"]["overrides"].as_array() {
        if overrides.len() > 1 {
            return Err(INVALID.into());
        }
        if let Some(alarm) = overrides.first() {
            if alarm["method"] != "popup" {
                return Err(INVALID.into());
            }
            let minutes = alarm["minutes"].as_u64().ok_or(INVALID)?;
            body += &format!(
                "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT{minutes}M\r\nDESCRIPTION:{}\r\nEND:VALARM\r\n",
                escape(required(item, "summary")?)
            );
        }
    }
    body += "END:VEVENT\r\nEND:VCALENDAR\r\n";
    Ok(body)
}
fn google_date(head: &str, s: &str) -> Result<Value> {
    if !s.is_ascii() {
        return Err(INVALID.into());
    }
    if s.len() == 8 {
        return Ok(json!({"date":format!("{}-{}-{}",&s[..4],&s[4..6],&s[6..])}));
    }
    if s.len() != 15 && s.len() != 16 {
        return Err(INVALID.into());
    }
    let mut time = format!(
        "{}-{}-{}T{}:{}:{}",
        &s[..4],
        &s[4..6],
        &s[6..8],
        &s[9..11],
        &s[11..13],
        &s[13..15]
    );
    let zone = if s.ends_with('Z') {
        time.push('Z');
        "UTC"
    } else {
        let zone = head
            .split(';')
            .find_map(|p| p.strip_prefix("TZID="))
            .ok_or("Indica una zona horaria antes de subir el evento.")?;
        let offset = agenda::zone_offset(zone, s)?;
        let magnitude = offset.abs();
        time += &format!(
            "{}{:02}:{:02}",
            if offset < 0 { "-" } else { "+" },
            magnitude / 3600,
            magnitude / 60 % 60
        );
        zone
    };
    Ok(json!({"dateTime":time,"timeZone":zone}))
}
fn convert(body: &str, old: Option<&Value>) -> Result<Value> {
    let mut data = json!({"description":"","location":"","recurrence":[]});
    let mut reminder = None;
    for (head, s) in properties(body, "BEGIN:VEVENT") {
        match head.split(';').next().unwrap_or("") {
            "SUMMARY" => data["summary"] = json!(s),
            "LOCATION" => data["location"] = json!(s),
            "DESCRIPTION" => data["description"] = json!(s),
            "DTSTART" => data["start"] = google_date(&head, &s)?,
            "DTEND" => data["end"] = google_date(&head, &s)?,
            "RRULE" => data["recurrence"] = json!([format!("RRULE:{s}")]),
            "BEGIN" if s == "VALARM" => break,
            _ => {}
        }
    }
    for (k, v) in properties(body, "BEGIN:VALARM") {
        if k == "TRIGGER" {
            reminder = Some(
                v.strip_prefix("-PT")
                    .and_then(|s| s.strip_suffix('M'))
                    .ok_or(INVALID)?
                    .parse::<u32>()?,
            );
        }
    }
    if let Some(minutes) = reminder {
        data["reminders"] =
            json!({"useDefault":false,"overrides":[{"method":"popup","minutes":minutes}]});
    } else if old.is_none_or(|v| v["reminders"]["useDefault"] != true) {
        data["reminders"] = json!({"useDefault":false,"overrides":[]});
    }
    if data["start"].is_null() || data["end"].is_null() || data["summary"].is_null() {
        return Err(INVALID.into());
    }
    Ok(data)
}
pub(super) fn write(
    api: &Api,
    collection: &Collection,
    row: Option<&Value>,
    name: &str,
    body: &str,
    tag: &str,
) -> Result<Value> {
    let mut patch = convert(body, row)?;
    let (method, url) = if row.is_some() {
        ("PATCH", collection.url(name))
    } else {
        // A deterministic, base32hex-compatible id prevents duplicate inserts
        // when an acknowledgement is lost and the user retries the same event.
        patch["id"] = json!(hash(name));
        (
            "POST",
            format!("{CALENDAR}/calendars/{}/events", encode(&collection.id)),
        )
    };
    api.request(method, &url, patch, tag)?
        .ok_or_else(|| INVALID.into())
}

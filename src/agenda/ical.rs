//! Shared ICS import/export and the stricter single-resource CalDAV dialect.
use super::*;
use std::collections::{HashMap, HashSet};

/// Qt expands this small subset. Never accept a rule if a field would be lost.
pub(super) fn validate_rule(rule: &str, start: &str) -> Result<()> {
    if rule.len() > 128 {
        return Err("Regla de repetición demasiado larga".into());
    }
    let mut keys = HashSet::new();
    for part in rule.split(';') {
        let (key, value) = part.split_once('=').ok_or("RRULE incompleta")?;
        if !keys.insert(key) {
            return Err("Campo RRULE repetido".into());
        }
        match key {
            "FREQ" if matches!(value, "DAILY" | "WEEKLY" | "MONTHLY" | "YEARLY") => {}
            "INTERVAL" | "COUNT"
                if value.bytes().all(|c| c.is_ascii_digit())
                    && (1..=9999).contains(&value.parse::<u32>()?) => {}
            "UNTIL" if value.len() == start.len() && value >= start => {
                date(value)?;
            }
            _ => return Err("Regla de repetición no compatible".into()),
        }
    }
    if !keys.contains("FREQ") || keys.contains("COUNT") && keys.contains("UNTIL") {
        return Err("Revisa la frecuencia y el fin de la serie".into());
    }
    Ok(())
}

fn utc(value: &str) -> bool {
    value.ends_with('Z') && date(value).is_ok()
}

// Keep common server fields when editing a resource. No arbitrary ICS fragments.
pub(super) fn validate_metadata(metadata: &str) -> Result<()> {
    for line in metadata.lines() {
        let (key, value) = line.split_once(':').ok_or("Propiedad ICS sin valor")?;
        match key {
            "CREATED" | "LAST-MODIFIED" if utc(value) => {}
            "SEQUENCE" if value.len() <= 10 && value.parse::<u32>().is_ok() => {}
            "CLASS" if matches!(value, "PUBLIC" | "PRIVATE" | "CONFIDENTIAL") => {}
            "TRANSP" if matches!(value, "OPAQUE" | "TRANSPARENT") => {}
            "STATUS" if matches!(value, "CONFIRMED" | "TENTATIVE") => {}
            _ => return Err("Metadatos de calendario no compatibles".into()),
        }
    }
    Ok(())
}

fn unescape(value: &str, strict: bool) -> Result<String> {
    let mut chars = value.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('N' | 'n') => out.push('\n'),
                Some(c @ ('\\' | ';' | ',')) => out.push(c),
                _ if strict => return Err("Escape de texto ICS incorrecto".into()),
                other => out.push(other.unwrap_or(c)),
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn datetime(value: &str, params: &str, item: &mut Entry) -> Result<String> {
    date(value)?;
    let mut zone = None;
    let mut typed = false;
    for param in params.split(';').filter(|_| !params.is_empty()) {
        let (key, val) = param.split_once('=').ok_or("Parámetro de fecha inválido")?;
        if key.eq_ignore_ascii_case("TZID") && value.len() == 15 && zone.is_none() {
            let name = val
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(val);
            if name.is_empty() {
                return Err("TZID vacío".into());
            }
            zone = Some(name);
        } else if key.eq_ignore_ascii_case("VALUE")
            && !typed
            && val.eq_ignore_ascii_case(if value.len() == 8 {
                "DATE"
            } else {
                "DATE-TIME"
            })
        {
            typed = true;
        } else {
            return Err("Parámetros de fecha o zona horaria no compatibles".into());
        }
    }
    let zone = zone.unwrap_or_default();
    if (!item.start.is_empty() || !item.end.is_empty()) && item.tzid != zone {
        return Err("El inicio y el fin deben usar la misma zona horaria".into());
    }
    item.tzid = zone.into();
    Ok(value.into())
}

// Only relative DISPLAY alerts. No program, network or audio actions.
fn alarm(lines: &[&str], strict: bool) -> Result<(i64, String)> {
    let (mut display, mut minutes, mut description) = (false, None, None);
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("Aviso incompleto")?;
        match key.to_ascii_uppercase().as_str() {
            "ACTION" if !display && value.eq_ignore_ascii_case("DISPLAY") => display = true,
            "DESCRIPTION" if description.is_none() => description = Some(unescape(value, strict)?),
            "TRIGGER" | "TRIGGER;RELATED=START" if minutes.is_none() => {
                let (amount, scale) = match value {
                    "PT0S" | "PT0M" | "-PT0S" => ("0", 1),
                    v if v.starts_with("-PT") && v.ends_with('M') => (&v[3..v.len() - 1], 1),
                    v if v.starts_with("-PT") && v.ends_with('H') => (&v[3..v.len() - 1], 60),
                    v if v.starts_with("-P") && v.ends_with('D') => (&v[2..v.len() - 1], 1440),
                    _ => return Err("Intervalo de aviso no compatible".into()),
                };
                minutes = Some(i64::from(amount.parse::<u32>()?) * scale);
            }
            _ => return Err("Aviso de calendario no compatible".into()),
        }
    }
    if !display {
        return Err("Solo se admiten avisos visuales".into());
    }
    Ok((
        minutes.ok_or("Falta TRIGGER")?,
        description.ok_or("Falta DESCRIPTION")?,
    ))
}

fn component(task: bool, lines: &[&str], alerts: &[&str], strict: bool) -> Result<Entry> {
    let mut item = Entry {
        task,
        ..Entry::default()
    };
    let mut seen = HashSet::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or("Propiedad ICS sin valor")?;
        let (key, params) = name.split_once(';').unwrap_or((name, ""));
        let key = key.to_ascii_uppercase();
        if (strict || matches!(key.as_str(), "RRULE" | "DTSTART" | "DTEND" | "DUE" | "UID"))
            && !seen.insert(key.clone())
        {
            return Err("Propiedad ICS duplicada".into());
        }
        if strict && !params.is_empty() && !matches!(key.as_str(), "DTSTART" | "DTEND" | "DUE") {
            return Err("Parámetros ICS no compatibles".into());
        }
        match key.as_str() {
            "UID" => item.uid = unescape(value, strict)?,
            "SUMMARY" | "LOCATION" => {
                let mut field = unescape(value, strict)?;
                if strict && field.contains(['\n', '\r']) {
                    return Err("El título y el lugar deben ocupar una línea".into());
                }
                field = field.replace(['\n', '\r'], " ");
                if key == "SUMMARY" {
                    item.title = field
                } else {
                    item.location = field
                }
            }
            "DESCRIPTION" => item.notes = unescape(value, strict)?,
            "PRIORITY" => item.priority = value.parse()?,
            "DTSTART" => item.start = datetime(value, params, &mut item)?,
            "DTEND" if !task => item.end = datetime(value, params, &mut item)?,
            "DUE" if task => item.end = datetime(value, params, &mut item)?,
            "DTSTAMP" if utc(value) => item.stamp = value.into(),
            "STATUS" if value.eq_ignore_ascii_case("CANCELLED") => return Err("Cancelado".into()),
            "STATUS" if task => {
                if strict && !matches!(value, "COMPLETED" | "NEEDS-ACTION") {
                    return Err("Estado de tarea no compatible".into());
                }
                item.done = value.eq_ignore_ascii_case("COMPLETED");
            }
            "RRULE" if !value.is_empty() => item.rrule = value.to_ascii_uppercase(),
            "DURATION" | "RRULE" | "RECURRENCE-ID" | "RDATE" | "EXDATE" | "EXRULE" => {
                return Err("Duración o recurrencia no admitida".into());
            }
            _ => {
                let field = format!("{key}:{value}\n");
                match validate_metadata(&field) {
                    Ok(()) => item.metadata.push_str(&field),
                    Err(e) if strict => return Err(e),
                    Err(_) => {}
                }
            }
        }
    }
    if !alerts.is_empty() {
        match alarm(alerts, strict) {
            Ok((minutes, description)) if !task => {
                item.reminder = Some(minutes);
                if description != item.title {
                    item.alarm_text = description;
                }
            }
            _ if strict => return Err("Aviso de CalDAV no compatible".into()),
            _ => {}
        }
    }
    if !task && item.end.is_empty() && item.start.len() == 8 {
        item.end = date(&item.start)?
            .next_day()
            .ok_or("Fecha fuera de rango")?
            .format(format_description!("[year][month][day]"))?;
    }
    if item.uid.trim().is_empty() {
        if strict {
            return Err("Falta el UID del recurso CalDAV".into());
        }
        item.uid = format!(
            "{}@rustbird.local",
            blake3::hash(lines.join("\n").as_bytes())
        );
    }
    item.validate()?;
    Ok(item)
}

fn parse(contents: &str, strict: bool) -> Result<(Vec<Entry>, usize)> {
    if contents.len() as u64 > MAX_ICS || contents.contains('\0') {
        return Err("Tamaño o contenido ICS no válido".into());
    }
    let unfolded = contents
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    if unfolded.contains('\r') {
        return Err("Salto de línea ICS no válido".into());
    }
    let mut stack = Vec::new();
    let (mut fields, mut alerts, mut items): (Vec<&str>, Vec<&str>, Vec<Entry>) =
        (Vec::new(), Vec::new(), Vec::new());
    let mut exceptions = HashSet::new();
    let mut definitions = HashMap::new();
    let mut definition = Vec::new();
    let (mut calendars, mut skipped) = (0, 0);
    let mut has_alarm = false;
    let mut headers = HashSet::new();
    for line in unfolded.lines().filter(|l| !l.is_empty()) {
        let (key, value) = line.split_once(':').ok_or("Línea ICS no válida")?;
        // Collect the entire zone first. A definition can legally follow its
        // VEVENT. Never let a custom definition silently shadow an IANA name.
        if !definition.is_empty() {
            definition.push(line);
            if key.eq_ignore_ascii_case("END") && value.eq_ignore_ascii_case("VTIMEZONE") {
                let mut ids = definition.iter().filter_map(|line: &&str| {
                    let (key, id) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("TZID").then_some(id)
                });
                let id = ids.next().ok_or("VTIMEZONE sin TZID")?;
                if id.is_empty() || ids.next().is_some() || definitions.contains_key(id) {
                    return Err("Definición de zona ambigua".into());
                }
                let body = definition.join("\n");
                definitions.insert(id, body);
                definition.clear();
            }
            continue;
        }
        if key.eq_ignore_ascii_case("BEGIN") {
            match stack.len() {
                0 if value.eq_ignore_ascii_case("VCALENDAR") => calendars += 1,
                0 => return Err("Falta VCALENDAR".into()),
                1 if value.eq_ignore_ascii_case("VTIMEZONE") => {
                    definition.push(line);
                    continue;
                }
                1 if value.eq_ignore_ascii_case("VTODO")
                    || value.eq_ignore_ascii_case("VEVENT") => {}
                2 if !has_alarm && value.eq_ignore_ascii_case("VALARM") => has_alarm = true,
                _ if strict => return Err("Componente CalDAV no compatible".into()),
                _ => {}
            }
            stack.push(value);
        } else if key.eq_ignore_ascii_case("END") {
            if !stack.pop().is_some_and(|s| s.eq_ignore_ascii_case(value)) {
                return Err("Componente ICS sin cerrar".into());
            }
            if stack.len() == 1 {
                let task = value.eq_ignore_ascii_case("VTODO");
                if task || value.eq_ignore_ascii_case("VEVENT") {
                    if strict && has_alarm && alerts.is_empty() {
                        return Err("Aviso vacío".into());
                    }
                    match component(task, &fields, &alerts, strict) {
                        Ok(item) => items.push(item),
                        Err(e) if strict => return Err(e),
                        Err(_) => {
                            skipped += 1;
                            // An exception without its original slot would render
                            // the wrong series. Skip that master as well.
                            if fields
                                .iter()
                                .any(|f| f.to_ascii_uppercase().starts_with("RECURRENCE-ID"))
                            {
                                for f in &fields {
                                    if let Some((name, value)) = f.split_once(':')
                                        && name
                                            .split(';')
                                            .next()
                                            .is_some_and(|key| key.eq_ignore_ascii_case("UID"))
                                    {
                                        exceptions.insert(unescape(value, false)?);
                                    }
                                }
                            }
                        }
                    }
                }
                fields.clear();
                alerts.clear();
                has_alarm = false;
            }
        } else {
            match stack.len() {
                0 => return Err("Contenido fuera del calendario".into()),
                1 if strict => {
                    let key = key.to_ascii_uppercase();
                    if !headers.insert(key.clone())
                        || !matches!(
                            (key.as_str(), value),
                            ("VERSION", "2.0") | ("PRODID", _) | ("CALSCALE", "GREGORIAN")
                        )
                    {
                        return Err("Cabecera CalDAV no compatible".into());
                    }
                }
                2 => fields.push(line),
                3 if stack[2].eq_ignore_ascii_case("VALARM") => alerts.push(line),
                _ => {}
            }
        }
    }
    if !stack.is_empty() || !definition.is_empty() || items.is_empty() && skipped == 0 {
        return Err("El archivo ICS está incompleto o no contiene eventos ni tareas".into());
    }
    if strict && (calendars != 1 || items.len() != 1) {
        return Err("Se necesita un único evento o tarea por recurso".into());
    }
    let before = items.len();
    if strict
        && !definitions.is_empty()
        && (definitions.len() != 1 || !definitions.contains_key(items[0].tzid.as_str()))
    {
        return Err("VTIMEZONE ajeno al recurso".into());
    }
    for item in &mut items {
        if let Some(definition) = definitions.get(item.tzid.as_str()) {
            if definition.len() > 2048 {
                if strict {
                    return Err("Definición de zona demasiado extensa".into());
                }
                exceptions.insert(item.uid.clone());
                continue;
            }
            item.vtimezone = definition.clone();
            if let Err(e) = item.validate() {
                if strict {
                    return Err(e);
                }
                exceptions.insert(item.uid.clone());
            }
        }
    }
    items.retain(|i| !exceptions.contains(&i.uid));
    skipped += before - items.len();
    Ok((items, skipped))
}

pub(super) fn remote(body: &str) -> Result<Entry> {
    parse(body, true)?
        .0
        .pop()
        .ok_or_else(|| "Falta el recurso CalDAV".into())
}

pub(super) fn import(db: &Db, contents: &str) -> Result<String> {
    let (mut items, skipped) = parse(contents, false)?;
    let mut added = 0;
    db.write(|| {
        for item in &mut items {
            added += usize::from(item.save(db, true)?);
        }
        Ok(())
    })?;
    let duplicates = items.len() - added;
    Ok(format!(
        "Nuevos {added} · Duplicados {duplicates} · Omitidos {skipped}"
    ))
}

fn line(out: &mut String, name: &str, value: &str) {
    // Fold at 75 octets, counting the continuation space, keeping UTF-8 intact.
    let mut length = 0;
    for c in name.chars().chain([':']).chain(value.chars()) {
        if length + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            length = 1;
        }
        out.push(c);
        length += c.len_utf8();
    }
    out.push_str("\r\n");
}

fn text_line(out: &mut String, name: &str, value: &str) {
    let value = value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\n")
        .replace(['\r', '\n'], "\\n");
    line(out, name, &value);
}

pub(super) fn export(items: &[Entry]) -> Result<String> {
    if items.is_empty() {
        return Err("La agenda está vacía".into());
    }
    let mut out =
        String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Rustbird//Agenda//ES\r\n");
    let mut definitions = HashSet::new();
    for item in items {
        item.validate()?;
        if !item.vtimezone.is_empty() && definitions.insert(&item.tzid) {
            for field in item.vtimezone.lines() {
                let (name, value) = field.split_once(':').ok_or("Línea de zona no válida")?;
                line(&mut out, name, value);
            }
        }
    }
    for item in items {
        let kind = if item.task { "VTODO" } else { "VEVENT" };
        line(&mut out, "BEGIN", kind);
        line(
            &mut out,
            "DTSTAMP",
            if item.stamp.is_empty() {
                "19700101T000000Z"
            } else {
                &item.stamp
            },
        );
        for (name, value) in [
            ("UID", &item.uid),
            ("SUMMARY", &item.title),
            ("LOCATION", &item.location),
            ("DESCRIPTION", &item.notes),
        ] {
            if !value.is_empty() {
                text_line(&mut out, name, value);
            }
        }
        for (name, value) in [
            ("DTSTART", &item.start),
            (if item.task { "DUE" } else { "DTEND" }, &item.end),
        ] {
            if value.len() == 8 {
                line(&mut out, &format!("{name};VALUE=DATE"), value);
            } else if !value.is_empty() && !item.tzid.is_empty() {
                line(&mut out, &format!("{name};TZID={}", item.tzid), value);
            } else if !value.is_empty() {
                line(&mut out, name, value);
            }
        }
        if item.priority != 0 {
            line(&mut out, "PRIORITY", &item.priority.to_string());
        }
        if item.task {
            line(
                &mut out,
                "STATUS",
                if item.done {
                    "COMPLETED"
                } else {
                    "NEEDS-ACTION"
                },
            );
        }
        for field in item.metadata.lines() {
            if let Some((key, value)) = field.split_once(':') {
                line(&mut out, key, value);
            }
        }
        if !item.rrule.is_empty() {
            line(&mut out, "RRULE", &item.rrule);
        }
        if let Some(minutes) = item.reminder {
            line(&mut out, "BEGIN", "VALARM");
            line(&mut out, "ACTION", "DISPLAY");
            line(&mut out, "TRIGGER", &format!("-PT{minutes}M"));
            text_line(
                &mut out,
                "DESCRIPTION",
                if item.alarm_text.is_empty() {
                    &item.title
                } else {
                    &item.alarm_text
                },
            );
            line(&mut out, "END", "VALARM");
        }
        line(&mut out, "END", kind);
    }
    out.push_str("END:VCALENDAR\r\n");
    Ok(out)
}

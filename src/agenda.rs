//! Local calendar and task list. Times are UTC, floating or local to a stored TZID.
//! An all-day event ends at the *exclusive* DATE in DTEND.
use crate::{
    Result,
    sqlite::{Db, Value::*},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use time::{Date, OffsetDateTime, Time, macros::format_description};

mod ical;
use ical::{export, import};

type Ui = fn(&str, Value) -> Value;
const MAX_ICS: u64 = 8 * 1024 * 1024;

fn init(db: &Db) -> Result<()> {
    db.exec(
        "CREATE TABLE IF NOT EXISTS rustbird_agenda(
           uid TEXT PRIMARY KEY NOT NULL, task INTEGER NOT NULL, title TEXT NOT NULL,
           start TEXT NOT NULL, finish TEXT NOT NULL, location TEXT NOT NULL,
           notes TEXT NOT NULL, done INTEGER NOT NULL, priority INTEGER NOT NULL)",
        &[],
    )?;
    // Older profiles already have this table. ALTER in place, including when
    // called from the sync coordinator's existing transaction.
    let columns = db.query("PRAGMA table_info(rustbird_agenda)", &[], |r| r.text(1))?;
    for (name, kind) in [
        ("rrule", "TEXT NOT NULL DEFAULT ''"),
        ("reminder", "INTEGER NOT NULL DEFAULT -1"),
        ("alarm_text", "TEXT NOT NULL DEFAULT ''"),
        ("stamp", "TEXT NOT NULL DEFAULT '19700101T000000Z'"),
        ("metadata", "TEXT NOT NULL DEFAULT ''"),
        ("tzid", "TEXT NOT NULL DEFAULT ''"),
        ("vtimezone", "TEXT NOT NULL DEFAULT ''"),
    ] {
        if !columns.iter().any(|c| c == name) {
            db.exec(
                &format!("ALTER TABLE rustbird_agenda ADD COLUMN {name} {kind}"),
                &[],
            )?;
        }
    }
    Ok(())
}

#[derive(Default, Debug)]
struct Entry {
    uid: String,
    task: bool,
    title: String,
    start: String,
    end: String,
    location: String,
    notes: String,
    done: bool,
    priority: i64,
    rrule: String,
    reminder: Option<i64>,
    alarm_text: String,
    stamp: String,
    metadata: String,
    tzid: String,
    vtimezone: String,
}

const SELECT_ENTRY: &str = "SELECT uid,task,title,start,finish,location,notes,done,priority,
                rrule,reminder,alarm_text,stamp,metadata,tzid,vtimezone
         FROM rustbird_agenda";
fn entry_from_row(r: &crate::sqlite::Row) -> Entry {
    Entry {
        uid: r.text(0),
        task: r.int(1) != 0,
        title: r.text(2),
        start: r.text(3),
        end: r.text(4),
        location: r.text(5),
        notes: r.text(6),
        done: r.int(7) != 0,
        priority: r.int(8),
        rrule: r.text(9),
        reminder: (r.int(10) >= 0).then(|| r.int(10)),
        alarm_text: r.text(11),
        stamp: r.text(12),
        metadata: r.text(13),
        tzid: r.text(14),
        vtimezone: r.text(15),
    }
}
fn entries(db: &Db) -> Result<Vec<Entry>> {
    db.query(
        &format!("{SELECT_ENTRY} ORDER BY task, done, start, finish, title"),
        &[],
        entry_from_row,
    )
}
pub(super) fn dav_item(store: &Store, uid: &str) -> Result<Option<String>> {
    let item = store
        .connection()
        .query(
            &format!("{SELECT_ENTRY} WHERE uid=?"),
            &[Text(uid)],
            entry_from_row,
        )?
        .pop();
    item.map(|item| export(&[item])).transpose()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn date(value: &str) -> Result<Date> {
    let v = value.strip_suffix('Z').unwrap_or(value);
    if !v.is_ascii()
        || !(v.len() == 8 && value.len() == 8 || v.len() == 15 && v.as_bytes()[8] == b'T')
        || !v
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 8 || b.is_ascii_digit())
    {
        return Err("Fecha de calendario incorrecta".into());
    }
    let year = v[..4].parse()?;
    if year < 1753 {
        return Err("Fecha fuera del intervalo del calendario".into());
    }
    if v.len() == 15 {
        Time::from_hms(v[9..11].parse()?, v[11..13].parse()?, v[13..].parse()?)?;
    }
    Ok(Date::from_calendar_date(
        year,
        v[4..6].parse::<u8>()?.try_into()?,
        v[6..8].parse()?,
    )?)
}

unsafe extern "C" {
    fn rustbird_agenda_definition(
        zone: *const std::ffi::c_char,
        body: *const std::ffi::c_char,
    ) -> bool;
    fn rustbird_agenda_offset(zone: *const std::ffi::c_char, local: i64) -> i32;
}

/// Offset east of UTC in seconds, for an IANA zone and local YYYYMMDDTHHMMSS.
/// Repeated clocks use the first occurrence. Missing local times are rejected.
pub fn zone_offset(tzid: &str, local: &str) -> Result<i32> {
    Ok(zoned_time(tzid, local)?.1)
}

fn zoned_time(tzid: &str, local: &str) -> Result<(time::PrimitiveDateTime, i32)> {
    let day = date(local)?;
    if local.len() != 15
        || tzid.len() > 128
        || tzid.split('/').any(str::is_empty)
        || !tzid
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-+".contains(&c))
    {
        return Err("Fecha local o identificador de zona no válido".into());
    }
    let wall = day.with_hms(
        local[9..11].parse()?,
        local[11..13].parse()?,
        local[13..].parse()?,
    )?;
    let name = std::ffi::CString::new(tzid)?;
    // SAFETY: name is NUL-terminated and remains alive throughout the synchronous
    // call. Qt uses its installed time-zone database without touching the GUI.
    let offset =
        unsafe { rustbird_agenda_offset(name.as_ptr(), wall.assume_utc().unix_timestamp()) };
    if offset == i32::MIN {
        return Err("Zona horaria desconocida u hora local inexistente".into());
    }
    Ok((wall, offset))
}

fn utc_stamp(tzid: &str, local: &str) -> Result<String> {
    let (wall, offset) = zoned_time(tzid, local)?;
    let dt = wall
        .checked_sub(time::Duration::seconds(i64::from(offset)))
        .ok_or("Fecha fuera de rango")?;
    Ok(dt.format(format_description!(
        "[year][month][day]T[hour][minute][second]Z"
    ))?)
}

impl Entry {
    fn from_ui(v: &Value) -> Self {
        Self {
            uid: text(v, "uid").into(),
            task: v["task"].as_bool().unwrap_or_default(),
            title: text(v, "title").trim().into(),
            start: text(v, "start").into(),
            end: text(v, "end").into(),
            location: text(v, "location").trim().into(),
            notes: text(v, "notes").into(),
            done: v["done"].as_bool().unwrap_or_default(),
            priority: v["priority"].as_i64().unwrap_or_default(),
            rrule: text(v, "rrule").into(),
            reminder: v["reminder"].as_i64(),
            alarm_text: text(v, "alarmText").into(),
            metadata: text(v, "metadata").into(),
            tzid: text(v, "tzid").into(),
            vtimezone: text(v, "vtimezone").into(),
            ..Self::default()
        }
    }

    fn row(&self) -> Value {
        json!({
            "uid":self.uid, "task":self.task, "title":self.title, "start":self.start,
            "end":self.end, "tzid":self.tzid, "vtimezone":self.vtimezone, "location":self.location, "notes":self.notes,
            "done":self.done, "priority":self.priority, "rrule":self.rrule,
            "reminder":self.reminder, "alarmText":self.alarm_text, "metadata":self.metadata
        })
    }

    fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty()
            || self.title.len() > 4096
            || self.location.len() > 4096
            || self.uid.len() > 4096
            || self.uid.chars().any(char::is_control)
            || self.alarm_text.len() > 4096
            || self.reminder.is_some_and(|m| !(0..=10080).contains(&m))
            || self.task && (self.reminder.is_some() || !self.rrule.is_empty())
            || self.notes.len() > 65536
            || !(0..=9).contains(&self.priority)
            || (!self.task && (self.start.is_empty() || self.end.is_empty() || self.done))
        {
            return Err("Revisa el título, las fechas y la extensión de las notas".into());
        }
        let (start, end) = (&self.start, &self.end);
        if !start.is_empty() {
            date(start)?;
        }
        if !end.is_empty() {
            date(end)?;
            if !start.is_empty() && (end.len() != start.len() || end <= start) {
                return Err("El fin tiene que ser posterior al inicio".into());
            }
        }
        let mut rule_start = start.clone();
        if !self.tzid.is_empty() {
            if start.is_empty() && end.is_empty() {
                return Err("La zona horaria requiere una fecha con hora".into());
            }
            if !start.is_empty() {
                rule_start = utc_stamp(&self.tzid, start)?;
            }
            if !end.is_empty() && utc_stamp(&self.tzid, end)? <= rule_start {
                return Err("El fin tiene que ser posterior al inicio".into());
            }
        }
        if !self.rrule.is_empty() {
            ical::validate_rule(&self.rrule, &rule_start)?;
            if (date(end)? - date(start)?).whole_days() > 366 {
                return Err("Cada evento de una serie puede durar hasta 366 días".into());
            }
        }
        if !self.vtimezone.is_empty() {
            if self.tzid.is_empty()
                || self.vtimezone.len() > 2048
                || [start, end]
                    .iter()
                    .any(|d| !d.is_empty() && d.as_str() < "2008")
            {
                return Err("Definición de zona no compatible".into());
            }
            let zone = std::ffi::CString::new(self.tzid.as_str())?;
            let body = std::ffi::CString::new(self.vtimezone.as_str())?;
            // SAFETY: both strings live through the synchronous comparison with
            // the system rules. Arbitrary ICS payloads cannot be re-exported.
            if !unsafe { rustbird_agenda_definition(zone.as_ptr(), body.as_ptr()) } {
                return Err(
                    "La definición de zona no coincide con las reglas IANA admitidas".into(),
                );
            }
        }
        ical::validate_metadata(&self.metadata)?;
        Ok(())
    }

    fn save(&mut self, db: &Db, importing: bool) -> Result<bool> {
        self.validate()?;
        let editing = !importing && !self.uid.is_empty();
        if self.uid.is_empty() {
            self.uid = db
                .query(
                    "SELECT lower(hex(randomblob(16))) || '@rustbird.local'",
                    &[],
                    |r| r.text(0),
                )?
                .remove(0);
        }
        if self.stamp.is_empty() {
            self.stamp = now_stamp()?;
        }
        let sql = if editing {
            "UPDATE rustbird_agenda SET title=?, start=?, finish=?, location=?, notes=?,
             done=?, priority=?, rrule=?, reminder=?, alarm_text=?, stamp=?, metadata=?, tzid=?, vtimezone=?
             WHERE task=? AND uid=?"
        } else {
            "INSERT INTO rustbird_agenda(title,start,finish,location,notes,done,priority,
              rrule,reminder,alarm_text,stamp,metadata,tzid,vtimezone,task,uid)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(uid) DO NOTHING"
        };
        let changed = db.exec(
            sql,
            &[
                Text(&self.title),
                Text(&self.start),
                Text(&self.end),
                Text(&self.location),
                Text(&self.notes),
                Int(self.done.into()),
                Int(self.priority),
                Text(&self.rrule),
                Int(self.reminder.unwrap_or(-1)),
                Text(&self.alarm_text),
                Text(&self.stamp),
                Text(&self.metadata),
                Text(&self.tzid),
                Text(&self.vtimezone),
                Int(self.task.into()),
                Text(&self.uid),
            ],
        )?;
        if !importing && changed != 1 {
            return Err("El elemento de la agenda ha cambiado".into());
        }
        Ok(changed == 1)
    }
}

fn now_stamp() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(format_description!(
        "[year][month][day]T[hour][minute][second]Z"
    ))?)
}

/// The stored DTSTAMP keeps unchanged resources byte-stable between syncs.
pub fn dav_entries(store: &Store) -> Result<Vec<(String, String)>> {
    let db = store.connection();
    init(db)?;
    entries(db)?
        .into_iter()
        .map(|item| {
            let body = export(std::slice::from_ref(&item))?;
            Ok((item.uid, body))
        })
        .collect()
}

pub fn dav_uid(body: &str) -> Result<String> {
    Ok(ical::remote(body)?.uid)
}

pub fn dav_put(store: &Store, body: &str, expected: Option<&str>) -> Result<String> {
    let mut entry = ical::remote(body)?;
    if expected.is_some_and(|uid| uid != entry.uid) {
        return Err("El UID del elemento CalDAV ha cambiado".into());
    }
    let db = store.connection();
    init(db)?;
    if !entry.save(db, expected.is_none())? {
        return Err("El UID de CalDAV ya existe en la agenda".into());
    }
    Ok(entry.uid)
}

pub fn dav_remove(store: &Store, uid: &str) -> Result<()> {
    let db = store.connection();
    init(db)?;
    delete(db, uid)
}

fn delete(db: &Db, uid: &str) -> Result<()> {
    if db.exec("DELETE FROM rustbird_agenda WHERE uid=?", &[Text(uid)])? == 0 {
        return Err("El elemento ya no existe".into());
    }
    Ok(())
}

fn action(db: &Db, request: &Value) -> Result<Value> {
    let uid = text(request, "uid");
    match text(request, "action") {
        "save" => {
            let mut item = Entry::from_ui(request);
            item.save(db, false)?;
            Ok(json!({"select":item.uid}))
        }
        "delete" => {
            delete(db, uid)?;
            Ok(json!({}))
        }
        "toggle" => {
            if db.exec(
                "UPDATE rustbird_agenda SET done=1-done, stamp=? WHERE uid=? AND task=1",
                &[Text(&now_stamp()?), Text(uid)],
            )? == 0
            {
                return Err("No se encontró la tarea".into());
            }
            Ok(json!({"select":uid}))
        }
        "import" => {
            let mut contents = String::new();
            File::open(text(request, "path"))?
                .take(MAX_ICS + 1)
                .read_to_string(&mut contents)?;
            if contents.len() as u64 > MAX_ICS {
                return Err("El archivo ICS supera los 8 MiB".into());
            }
            let message = import(db, &contents)?;
            Ok(json!({"message":message, "imported":true}))
        }
        "export" => {
            let path = Path::new(text(request, "path"));
            let contents = export(&entries(db)?)?;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
            file.write_all(contents.as_bytes())?;
            file.sync_all()?;
            Ok(json!({"message":"Se ha exportado la agenda completa."}))
        }
        _ => Err("Acción de agenda desconocida".into()),
    }
}

/// Replace the active profile's reminder schedule. Keep the Qt timer independent
/// of mailbox polling, including when the calendar or another dialog is open.
pub fn refresh_reminders(store: &Store, ui: Ui) -> Result<()> {
    let db = store.connection();
    init(db)?;
    let reminders = db.query(
        "SELECT start,finish,rrule,reminder,tzid FROM rustbird_agenda WHERE reminder>=0 AND task=0",
        &[],
        |r| json!({"start":r.text(0), "end":r.text(1), "rrule":r.text(2), "reminder":r.int(3), "tzid":r.text(4)}),
    )?;
    ui("agenda", json!({"reminders":reminders}));
    Ok(())
}

pub fn run(store: &Store, ui: Ui, tasks: bool) -> Result<()> {
    let db = store.connection();
    init(db)?;
    let mut response = json!({"tasks":tasks});
    loop {
        let items = match entries(db) {
            Ok(items) => items,
            Err(e) => {
                ui("agenda", json!({"close":true}));
                return Err(e);
            }
        };
        response["rows"] = items.iter().map(Entry::row).collect();
        let request = ui("agenda", response);
        if text(&request, "action").is_empty() {
            return Ok(());
        }
        response = action(db, &request)
            .and_then(|answer| {
                if matches!(text(&request, "action"), "save" | "delete" | "import") {
                    refresh_reminders(store, ui)?;
                }
                Ok(answer)
            })
            .unwrap_or_else(|e| json!({"error":e.to_string()}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Result<Db> {
        let db = Db::open(Path::new(":memory:"))?;
        init(&db)?;
        Ok(db)
    }

    #[test]
    fn edit_toggle_and_delete_local_entries() -> Result<()> {
        let db = memory()?;
        let mut task = json!({"action":"save", "task":true, "title":"Llamada", "priority":1});
        let uid = action(&db, &task)?["select"].clone();
        assert!(!uid.as_str().unwrap().is_empty());
        task["uid"] = uid.clone();
        task["end"] = json!("20280102T114500Z");
        task["notes"] = json!("Revisar el acta");
        action(&db, &task)?;
        let toggle = json!({"action":"toggle", "uid":uid});
        action(&db, &toggle)?;
        init(&db)?;
        let items = entries(&db)?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].notes, "Revisar el acta");
        assert_eq!(items[0].end, "20280102T114500Z");
        assert!(items[0].done && items[0].task);
        action(&db, &toggle)?;
        assert!(!entries(&db)?[0].done);
        action(&db, &json!({"action":"delete", "uid":uid}))?;
        assert!(entries(&db)?.is_empty());
        assert!(action(&db, &task).is_err());
        Ok(())
    }

    #[test]
    fn invalid_dates_and_ranges_are_rejected() -> Result<()> {
        let db = memory()?;
        for start in [
            "",
            "1234567Z",
            "20250229",
            "20251231T240000",
            "20280230T090000Z",
            "💻💻",
            "2028-07-14",
            "20250301Z",
            "20290301",
            "20280301T120000",
        ] {
            let item = json!({"action":"save","title":"Reunión","start":start,"end":"20280301"});
            assert!(action(&db, &item).is_err(), "{start}");
        }
        let item = json!({"action":"save","title":"Reunión","start":"20280229","end":"20280301"});
        let uid = action(&db, &item)?["select"].clone();
        assert!(action(&db, &json!({"action":"toggle", "uid":uid})).is_err());
        assert_eq!(entries(&db)?.len(), 1);
        Ok(())
    }

    #[test]
    fn ics_round_trip_preserves_escaped_text_and_task_state() -> Result<()> {
        let db = memory()?;
        let entries = [
            Entry {
                uid: "evento@example.org".into(),
                title: "Árbol 🐦 ".repeat(20),
                start: "20280815T003000Z".into(),
                end: "20280815T024500Z".into(),
                location: "Sala 7, primera planta; este".into(),
                notes: "Texto: \\ y ,;\nBEGIN:VEVENT\nEND:VCALENDAR".into(),
                ..Entry::default()
            },
            Entry {
                uid: "tarea@example.org".into(),
                task: true,
                title: "Llamar".into(),
                end: "20280818".into(),
                priority: 1,
                done: true,
                ..Entry::default()
            },
        ];
        let ics = export(&entries)?;
        assert!(ics.lines().all(|l| l.len() <= 75));
        assert!(ics.contains("DUE;VALUE=DATE:20280818\r\n"));
        assert!(ics.contains("STATUS:COMPLETED\r\n"));
        assert!(import(&db, &ics)?.starts_with("Nuevos 2"));
        assert!(import(&db, &ics)?.contains("Duplicados 2"));
        let saved = super::entries(&db)?;
        assert_eq!(saved.len(), entries.len());
        for (old, new) in entries.iter().zip(saved) {
            assert_eq!(old.row(), new.row());
        }
        Ok(())
    }

    #[test]
    fn truncated_ics_cannot_partially_commit() -> Result<()> {
        let db = memory()?;
        let data = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20280229\nSUMMARY:Visita\n\
                    BEGIN:VALARM\nDESCRIPTION:Alarma\nEND:VALARM\nEND:VEVENT\n\
                    BEGIN:VEVENT\nSUMMARY:Serie\nDTSTART:20270101\nRRULE:FREQ=DAILY;BYDAY=MO\nEND:VEVENT\n";
        assert!(import(&db, data).is_err());
        assert!(entries(&db)?.is_empty());
        let report = import(&db, &format!("{data}END:VCALENDAR"))?;
        assert_eq!(report, "Nuevos 1 · Duplicados 0 · Omitidos 1");
        let saved = entries(&db)?;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].end, "20280301");
        assert!(saved[0].notes.is_empty());
        Ok(())
    }

    const SERIES: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:weekly\r\n\
        DTSTAMP:20280101T150000Z\r\nSUMMARY:Turno\r\nDTSTART:20280227T090000Z\r\n\
        DTEND:20280227T100000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=3\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nDESCRIPTION:Asegurar la sala\r\n\
        END:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn madrid() -> String {
        SERIES
            .replace(
                "DTSTART:20280227T090000Z",
                "DTSTART;VALUE=DATE-TIME;TZID=\"Europe/Madrid\":20280319T090000",
            )
            .replace(
                "DTEND:20280227T100000Z",
                "DTEND;TZID=Europe/Madrid:20280319T100000",
            )
            .replace("INTERVAL=2;COUNT=3", "UNTIL=20280402T070000Z")
    }

    #[test]
    fn zoned_series_round_trip_with_dav_editor_and_reminders() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        dav_put(&store, &madrid(), None)?;
        let first = dav_entries(&store)?.remove(0).1;
        assert!(first.contains("DTSTART;TZID=Europe/Madrid:20280319T090000\r\n"));
        assert!(first.contains("DTEND;TZID=Europe/Madrid:20280319T100000\r\n"));
        assert!(first.contains("UNTIL=20280402T070000Z"));
        refresh_reminders(&store, |_, data| {
            assert_eq!(data["reminders"][0]["tzid"], "Europe/Madrid");
            assert_eq!(data["reminders"][0]["start"], "20280319T090000");
            json!({})
        })?;
        let db = memory()?;
        assert!(import(&db, &first)?.starts_with("Nuevos 1"));
        assert_eq!(export(&entries(&db)?)?, first);
        let mut row = entries(&db)?[0].row();
        row["action"] = json!("save");
        row["title"] = json!("Reunión");
        action(&db, &row)?;
        let edited = export(&entries(&db)?)?;
        assert!(edited.contains("DTSTART;TZID=Europe/Madrid:20280319T090000"));
        assert!(edited.contains("SUMMARY:Reunión"));
        let todo = "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:tz-task\nSUMMARY:Visita\n\
                    DUE;TZID=Asia/Tokyo:20280302T174500\nEND:VTODO\nEND:VCALENDAR";
        dav_put(&store, todo, None)?;
        assert!(
            dav_item(&store, "tz-task")?
                .unwrap()
                .contains("DUE;TZID=Asia/Tokyo:20280302T174500")
        );
        Ok(())
    }

    #[test]
    fn embedded_zone_must_agree_with_the_installed_transitions() -> Result<()> {
        const ZONE: &str = "BEGIN:VTIMEZONE
TZID:Europe/Madrid
X-LIC-LOCATION:Europe/Madrid
BEGIN:DAYLIGHT
TZOFFSETFROM:+0100
TZOFFSETTO:+0200
TZNAME:CEST
DTSTART:19700329T020000
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU
END:DAYLIGHT
BEGIN:STANDARD
TZOFFSETFROM:+0200
TZOFFSETTO:+0100
TZNAME:CET
DTSTART:19701025T030000
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU
END:STANDARD
END:VTIMEZONE";
        let resource = madrid().replace("END:VCALENDAR", &format!("{ZONE}\nEND:VCALENDAR"));
        let store = Store::open(Path::new(":memory:"))?;
        dav_put(&store, &resource, None)?;
        let saved = dav_item(&store, "weekly")?.unwrap();
        assert!(saved.contains(&ZONE.replace('\n', "\r\n")));
        let db = memory()?;
        assert!(import(&db, &saved)?.starts_with("Nuevos 1"));
        assert_eq!(export(&entries(&db)?)?, saved);
        for bad in ["BYMONTH=4", "BYMONTH=3\nX-EXTRA:unsafe"] {
            let mismatch = resource.replace("BYMONTH=3", bad);
            assert!(dav_put(&store, &mismatch, Some("weekly")).is_err());
            assert!(import(&db, &mismatch)?.ends_with("Omitidos 1"));
        }
        assert_eq!(dav_item(&store, "weekly")?.unwrap(), saved);
        Ok(())
    }

    #[test]
    fn detached_exception_with_tzid_and_typed_uid_skips_its_master() -> Result<()> {
        let db = memory()?;
        let body = madrid().replace(
            "END:VCALENDAR",
            "BEGIN:VEVENT\nUID;VALUE=TEXT:weekly\n\
             RECURRENCE-ID;TZID=Europe/Madrid:20280326T090000\nSTATUS:CANCELLED\n\
             END:VEVENT\nEND:VCALENDAR",
        );
        assert!(dav_uid(&body).is_err());
        assert_eq!(import(&db, &body)?, "Nuevos 0 · Duplicados 0 · Omitidos 2");
        assert!(entries(&db)?.is_empty());
        Ok(())
    }

    #[test]
    fn zone_offsets_follow_the_event_clock() -> Result<()> {
        assert_eq!(zone_offset("Europe/Madrid", "20280319T090000")?, 3600);
        assert_eq!(zone_offset("Europe/Madrid", "20280326T090000")?, 7200);
        assert_eq!(zone_offset("Europe/Madrid", "20281029T023000")?, 7200);
        assert!(zone_offset("Europe/Madrid", "20280326T023000").is_err());
        assert_eq!(zone_offset("America/New_York", "20280319T090000")?, -14400);
        assert_eq!(zone_offset("Asia/Kathmandu", "20280319T090000")?, 20700);
        Ok(())
    }

    #[test]
    fn bad_time_zones_and_mixed_representations_cannot_overwrite_a_series() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        dav_put(&store, &madrid(), None)?;
        let original = dav_entries(&store)?;
        for (find, replace) in [
            ("Europe/Madrid", "Europe/Unknown"),
            ("Europe/Madrid", "../etc/localtime"),
            ("20280319T090000", "20280326T023000"),
            ("20280319T090000", "20280319T090000Z"),
            ("20280319T090000", "20280319"),
            ("DTEND;TZID=Europe/Madrid", "DTEND;TZID=Europe/London"),
            ("DTEND;TZID=Europe/Madrid", "DTEND"),
            (
                "DTEND;TZID=Europe/Madrid",
                "DTEND;TZID=Europe/Madrid;TZID=Europe/Madrid",
            ),
            (
                "DTEND;TZID=Europe/Madrid",
                "DTEND;X-EXTRA=A;TZID=Europe/Madrid",
            ),
            ("UNTIL=20280402T070000Z", "UNTIL=20280402T070000"),
            ("UNTIL=20280402T070000Z", "UNTIL=20280319T075959Z"),
            (
                "BEGIN:VEVENT",
                "BEGIN:VTIMEZONE\nTZID:Europe/Madrid\nEND:VTIMEZONE\nBEGIN:VEVENT",
            ),
            (
                "END:VEVENT",
                "EXDATE;TZID=Europe/Madrid:20280326T090000\nEND:VEVENT",
            ),
        ] {
            let resource = madrid().replace(find, replace);
            assert!(
                dav_put(&store, &resource, Some("weekly")).is_err(),
                "{replace}"
            );
            assert!(
                import(&memory()?, &resource)?.ends_with("Omitidos 1"),
                "{replace}"
            );
        }
        assert_eq!(dav_entries(&store)?, original);
        Ok(())
    }

    #[test]
    fn stable_dav_calendar_including_alarm_and_task() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        let db = store.connection();
        assert_eq!(dav_uid(SERIES)?, "weekly");
        db.write(|| dav_put(&store, SERIES, None))?;
        let task = "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:task\nSUMMARY:Entrega\n\
                    DUE;VALUE=DATE:20280401\nSTATUS:COMPLETED\nEND:VTODO\nEND:VCALENDAR";
        db.write(|| dav_put(&store, task, None))?;
        let first = dav_entries(&store)?;
        assert_eq!(first.len(), 2);
        let fresh = Store::open(Path::new(":memory:"))?;
        assert!(dav_entries(&fresh)?.is_empty());
        for (uid, body) in &first {
            assert_eq!(dav_uid(body)?, *uid);
            assert_eq!(body.matches("BEGIN:VCALENDAR").count(), 1);
            assert_eq!(
                body.matches("BEGIN:VEVENT").count() + body.matches("BEGIN:VTODO").count(),
                1
            );
            assert!(import(fresh.connection(), body)?.starts_with("Nuevos 1"));
        }
        assert_eq!(first, dav_entries(&fresh)?);
        assert!(first[0].1.contains("DTSTAMP:20280101T150000Z"));
        assert!(first[0].1.contains("DESCRIPTION:Asegurar la sala"));
        assert!(first[0].1.contains("TRIGGER:-PT15M"));
        assert!(first[1].1.contains("STATUS:COMPLETED"));
        refresh_reminders(&store, |command, request| {
            assert_eq!(command, "agenda");
            assert_eq!(
                request["reminders"],
                json!([{
                    "start":"20280227T090000Z", "end":"20280227T100000Z",
                    "rrule":"FREQ=WEEKLY;INTERVAL=2;COUNT=3", "reminder":15, "tzid":""
                }])
            );
            json!({})
        })?;
        assert_eq!(first, dav_entries(&store)?);
        Ok(())
    }

    #[test]
    fn dav_respects_uid_type_and_transaction_boundaries() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        let db = store.connection();
        assert!(dav_put(&store, SERIES, Some("weekly")).is_err());
        assert_eq!(db.write(|| dav_put(&store, SERIES, None))?, "weekly");
        let edited = SERIES.replace("Turno", "Reunión\r\nCLASS:PRIVATE\r\nSEQUENCE:2");
        assert!(dav_put(&store, &edited, None).is_err());
        assert!(dav_put(&store, &edited, Some("wrong")).is_err());
        let task =
            "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:weekly\nSUMMARY:Fin\nEND:VTODO\nEND:VCALENDAR";
        assert!(dav_put(&store, task, Some("weekly")).is_err());
        assert!(
            db.write(|| {
                dav_put(&store, &edited, Some("weekly"))?;
                dav_remove(&store, "absent")
            })
            .is_err()
        );
        assert_eq!(entries(db)?[0].title, "Turno");
        db.write(|| dav_put(&store, &edited, Some("weekly")))?;
        let saved = dav_entries(&store)?;
        assert!(saved[0].1.contains("SUMMARY:Reunión"));
        assert!(saved[0].1.contains("CLASS:PRIVATE\r\nSEQUENCE:2"));
        db.write(|| dav_remove(&store, "weekly"))?;
        assert!(dav_entries(&store)?.is_empty());
        assert!(dav_remove(&store, "weekly").is_err());
        Ok(())
    }

    #[test]
    fn unsupported_dav_features_cannot_overwrite_local_entry() -> Result<()> {
        let store = Store::open(Path::new(":memory:"))?;
        dav_put(&store, SERIES, None)?;
        let original = dav_entries(&store)?;
        for (find, replace) in [
            ("UID:weekly\r\n", ""),
            ("UID:weekly", "UID:weekly\r\nUID:other"),
            (
                "UID:weekly",
                "UID:weekly\r\nATTENDEE:mailto:person@example.org",
            ),
            (
                "UID:weekly",
                "UID:weekly\r\nORGANIZER:mailto:person@example.org",
            ),
            ("UID:weekly", "UID:weekly\r\nX-UNKNOWN:detail"),
            (
                "BEGIN:VEVENT",
                "BEGIN:VTIMEZONE\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT",
            ),
            (
                "DTSTART:20280227T090000Z",
                "DTSTART;TZID=Europe/Madrid:20280227T090000",
            ),
            ("COUNT=3", "BYDAY=MO,TU"),
            ("COUNT=3", "COUNT=0"),
            ("COUNT=3", "COUNT=3;UNTIL=20280501T090000Z"),
            ("COUNT=3", "UNTIL=20280501"),
            ("COUNT=3", "UNTIL=20270227T090000Z"),
            ("COUNT=3", "COUNT=3;COUNT=4"),
            ("COUNT=3", "COUNT=3\r\nEXDATE:20280227T090000Z"),
            ("COUNT=3", "COUNT=3\r\nRECURRENCE-ID:20280227T090000Z"),
            ("INTERVAL=2", "INTERVAL=0"),
            ("TRIGGER:-PT15M", "TRIGGER:-P999999999D"),
            ("ACTION:DISPLAY", "ACTION:EMAIL"),
            (
                "END:VEVENT",
                "END:VEVENT\r\nBEGIN:VTODO\r\nUID:t\r\nSUMMARY:Fin\r\nEND:VTODO",
            ),
        ] {
            let resource = SERIES.replace(find, replace);
            assert!(dav_uid(&resource).is_err(), "{replace}");
            assert!(
                dav_put(&store, &resource, Some("weekly")).is_err(),
                "{replace}"
            );
        }
        assert!(dav_uid(&SERIES.repeat(2)).is_err());
        assert_eq!(original, dav_entries(&store)?);
        Ok(())
    }

    #[test]
    fn local_series_validate_and_skip_detached_exceptions() -> Result<()> {
        let db = memory()?;
        for freq in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
            let rule = format!("FREQ={freq};UNTIL=20281231");
            let request = json!({"action":"save", "title":freq, "rrule":rule,
                "start":"20280229", "end":"20280301", "reminder":0});
            action(&db, &request)?;
        }
        let output = export(&entries(&db)?)?;
        assert_eq!(output.matches("RRULE:").count(), 4);
        assert!(output.contains("TRIGGER:-PT0M"));
        let exception = SERIES.replace(
            "END:VCALENDAR",
            "BEGIN:VEVENT\nUID:weekly\n\
            RECURRENCE-ID:20280227T090000Z\nSUMMARY:Excepción\nEND:VEVENT\nEND:VCALENDAR",
        );
        assert_eq!(
            import(&db, &exception)?,
            "Nuevos 0 · Duplicados 0 · Omitidos 2"
        );
        assert_eq!(entries(&db)?.len(), 4);
        Ok(())
    }

    #[test]
    fn upgrades_legacy_agenda_without_changing_existing_events() -> Result<()> {
        let db = Db::open(Path::new(":memory:"))?;
        db.exec(
            "CREATE TABLE rustbird_agenda(uid TEXT PRIMARY KEY, task INTEGER,
            title TEXT, start TEXT, finish TEXT, location TEXT, notes TEXT,
            done INTEGER, priority INTEGER)",
            &[],
        )?;
        db.exec(
            "INSERT INTO rustbird_agenda VALUES(
            'old',0,'Llamada','20260501','20260502','','Notas',0,1)",
            &[],
        )?;
        init(&db)?;
        init(&db)?;
        let old = &entries(&db)?[0];
        assert_eq!(old.uid, "old");
        assert_eq!(old.notes, "Notas");
        assert!(old.rrule.is_empty() && old.reminder.is_none() && old.tzid.is_empty());
        Ok(())
    }
}

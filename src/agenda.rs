//! Local calendar and task list. Timed entries use the iCalendar UTC or floating
//! representation. An all-day event ends at the *exclusive* DATE in DTEND.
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
}

fn entries(db: &Db) -> Result<Vec<Entry>> {
    db.query(
        "SELECT uid,task,title,start,finish,location,notes,done,priority
         FROM rustbird_agenda ORDER BY task, done, start, finish, title",
        &[],
        |r| Entry {
            uid: r.text(0),
            task: r.int(1) != 0,
            title: r.text(2),
            start: r.text(3),
            end: r.text(4),
            location: r.text(5),
            notes: r.text(6),
            done: r.int(7) != 0,
            priority: r.int(8),
        },
    )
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
        }
    }

    fn row(&self) -> Value {
        json!({
            "uid":self.uid, "task":self.task, "title":self.title, "start":self.start,
            "end":self.end, "location":self.location, "notes":self.notes,
            "done":self.done, "priority":self.priority
        })
    }

    fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty()
            || self.title.len() > 4096
            || self.location.len() > 4096
            || self.uid.len() > 4096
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
        let sql = if editing {
            "UPDATE rustbird_agenda SET title=?, start=?, finish=?, location=?, notes=?,
             done=?, priority=? WHERE task=? AND uid=?"
        } else {
            "INSERT INTO rustbird_agenda(title,start,finish,location,notes,done,priority,task,uid)
             VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(uid) DO NOTHING"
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

fn action(db: &Db, request: &Value, ui: Ui) -> Result<Value> {
    let uid = text(request, "uid");
    match text(request, "action") {
        "save" => {
            let mut item = Entry::from_ui(request);
            item.save(db, false)?;
            Ok(json!({"select":item.uid}))
        }
        "delete" => {
            if db.exec("DELETE FROM rustbird_agenda WHERE uid=?", &[Text(uid)])? == 0 {
                return Err("El elemento ya no existe".into());
            }
            Ok(json!({}))
        }
        "toggle" => {
            if db.exec(
                "UPDATE rustbird_agenda SET done=1-done WHERE uid=? AND task=1",
                &[Text(uid)],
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
            let message = import(db, &contents, ui)?;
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
        response = action(db, &request, ui).unwrap_or_else(|e| json!({"error":e.to_string()}));
    }
}

// iCalendar interchange for standalone VEVENT and VTODO components. Never fetch
// external attachments or run VALARM actions from imported calendars.
fn unescape(value: &str) -> String {
    let mut chars = value.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('N' | 'n') => out.push('\n'),
                Some(c) => out.push(c),
                None => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn datetime(value: &str, params: &str, ui: Ui) -> Result<String> {
    date(value)?;
    for param in params.split(';') {
        if let Some((name, zone)) = param.split_once('=')
            && name.eq_ignore_ascii_case("TZID")
        {
            if value.len() != 15 {
                return Err("Zona horaria incompatible".into());
            }
            // Qt already has the system's IANA zone database and DST rules.
            let reply = ui(
                "agenda",
                json!({"zone":zone.trim_matches('"'), "local":value}),
            );
            let utc = text(&reply, "utc");
            date(utc)?;
            return Ok(utc.into());
        }
    }
    Ok(value.into())
}

fn component(task: bool, lines: &[&str], ui: Ui) -> Result<Entry> {
    let mut item = Entry {
        task,
        ..Entry::default()
    };
    for line in lines {
        let (params, value) = line.split_once(':').ok_or("Propiedad ICS sin valor")?;
        let key = params
            .split(';')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        match key.as_str() {
            "UID" => item.uid = unescape(value),
            "SUMMARY" => item.title = unescape(value).replace(['\r', '\n'], " "),
            "LOCATION" => item.location = unescape(value).replace(['\r', '\n'], " "),
            "DESCRIPTION" => item.notes = unescape(value),
            "PRIORITY" => item.priority = value.parse()?,
            "DTSTART" => item.start = datetime(value, params, ui)?,
            "DTEND" if !task => item.end = datetime(value, params, ui)?,
            "DUE" if task => item.end = datetime(value, params, ui)?,
            "STATUS" if value.eq_ignore_ascii_case("CANCELLED") => return Err("Cancelado".into()),
            "STATUS" if task => item.done = value.eq_ignore_ascii_case("COMPLETED"),
            "DURATION" | "RRULE" | "RECURRENCE-ID" | "RDATE" | "EXDATE" | "EXRULE" => {
                return Err("Duración o recurrencia no admitida".into());
            }
            _ => {}
        }
    }
    if !task && item.end.is_empty() && item.start.len() == 8 {
        item.end = date(&item.start)?
            .next_day()
            .ok_or("Fecha fuera de rango")?
            .format(format_description!("[year][month][day]"))?;
    }
    if item.uid.is_empty() {
        item.uid = format!(
            "{}@rustbird.local",
            blake3::hash(lines.join("\n").as_bytes())
        );
    }
    item.validate()?;
    Ok(item)
}

fn import(db: &Db, contents: &str, ui: Ui) -> Result<String> {
    let unfolded = contents
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut stack = Vec::new();
    let mut fields = Vec::new();
    let mut items = Vec::new();
    let mut skipped = 0;
    for line in unfolded.lines().filter(|l| !l.is_empty()) {
        let (key, value) = line.split_once(':').ok_or("Línea ICS no válida")?;
        if key.eq_ignore_ascii_case("BEGIN") {
            if stack.is_empty() && !value.eq_ignore_ascii_case("VCALENDAR") {
                return Err("Falta VCALENDAR".into());
            }
            stack.push(value);
        } else if key.eq_ignore_ascii_case("END") {
            if !stack.pop().is_some_and(|s| s.eq_ignore_ascii_case(value)) {
                return Err("Componente ICS sin cerrar".into());
            }
            if stack.len() == 1 {
                let task = value.eq_ignore_ascii_case("VTODO");
                if task || value.eq_ignore_ascii_case("VEVENT") {
                    match component(task, &fields, ui) {
                        Ok(item) => items.push(item),
                        Err(_) => skipped += 1,
                    }
                }
                fields.clear();
            }
        } else if stack.len() == 2 {
            fields.push(line);
        } else if stack.is_empty() {
            return Err("Contenido fuera del calendario".into());
        }
    }
    if !stack.is_empty() || items.is_empty() && skipped == 0 {
        return Err("El archivo ICS está incompleto o no contiene eventos ni tareas".into());
    }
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

fn export(items: &[Entry]) -> Result<String> {
    if items.is_empty() {
        return Err("La agenda está vacía".into());
    }
    let mut out =
        String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Rustbird//Agenda//ES\r\n");
    let stamp = OffsetDateTime::now_utc().format(format_description!(
        "[year][month][day]T[hour][minute][second]Z"
    ))?;
    for item in items {
        let kind = if item.task { "VTODO" } else { "VEVENT" };
        line(&mut out, "BEGIN", kind);
        line(&mut out, "DTSTAMP", &stamp);
        for (name, value) in [
            ("UID", &item.uid),
            ("SUMMARY", &item.title),
            ("LOCATION", &item.location),
            ("DESCRIPTION", &item.notes),
        ] {
            if !value.is_empty() {
                let value = value
                    .replace('\\', "\\\\")
                    .replace(';', "\\;")
                    .replace(',', "\\,")
                    .replace("\r\n", "\n")
                    .replace(['\r', '\n'], "\\n");
                line(&mut out, name, &value);
            }
        }
        for (name, value) in [
            ("DTSTART", &item.start),
            (if item.task { "DUE" } else { "DTEND" }, &item.end),
        ] {
            if value.len() == 8 {
                line(&mut out, &format!("{name};VALUE=DATE"), value);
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
        line(&mut out, "END", kind);
    }
    out.push_str("END:VCALENDAR\r\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_ui(_: &str, _: Value) -> Value {
        panic!("No se esperaba conversión de zona horaria")
    }

    fn memory() -> Result<Db> {
        let db = Db::open(Path::new(":memory:"))?;
        init(&db)?;
        Ok(db)
    }

    #[test]
    fn edit_toggle_and_delete_local_entries() -> Result<()> {
        let db = memory()?;
        let mut task = json!({"action":"save", "task":true, "title":"Llamada", "priority":1});
        let uid = action(&db, &task, no_ui)?["select"].clone();
        assert!(!uid.as_str().unwrap().is_empty());
        task["uid"] = uid.clone();
        task["end"] = json!("20280102T114500Z");
        task["notes"] = json!("Revisar el acta");
        action(&db, &task, no_ui)?;
        let toggle = json!({"action":"toggle", "uid":uid});
        action(&db, &toggle, no_ui)?;
        init(&db)?;
        let items = entries(&db)?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].notes, "Revisar el acta");
        assert_eq!(items[0].end, "20280102T114500Z");
        assert!(items[0].done && items[0].task);
        action(&db, &toggle, no_ui)?;
        assert!(!entries(&db)?[0].done);
        action(&db, &json!({"action":"delete", "uid":uid}), no_ui)?;
        assert!(entries(&db)?.is_empty());
        assert!(action(&db, &task, no_ui).is_err());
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
            assert!(action(&db, &item, no_ui).is_err(), "{start}");
        }
        let item = json!({"action":"save","title":"Reunión","start":"20280229","end":"20280301"});
        let uid = action(&db, &item, no_ui)?["select"].clone();
        assert!(action(&db, &json!({"action":"toggle", "uid":uid}), no_ui).is_err());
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
        assert!(import(&db, &ics, no_ui)?.starts_with("Nuevos 2"));
        assert!(import(&db, &ics, no_ui)?.contains("Duplicados 2"));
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
                    BEGIN:VEVENT\nSUMMARY:Serie\nDTSTART:20270101\nRRULE:FREQ=DAILY\nEND:VEVENT\n";
        assert!(import(&db, data, no_ui).is_err());
        assert!(entries(&db)?.is_empty());
        let report = import(&db, &format!("{data}END:VCALENDAR"), no_ui)?;
        assert_eq!(report, "Nuevos 1 · Duplicados 0 · Omitidos 1");
        let saved = entries(&db)?;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].end, "20280301");
        assert!(saved[0].notes.is_empty());
        Ok(())
    }
}

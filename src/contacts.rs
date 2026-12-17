//! Local address book. Each address has its own entry, including on vCard import.
use crate::{
    Result,
    mail::valid_address,
    sqlite::{Db, Value::*},
    store::{Report, Store},
};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Read, Write},
    os::unix::fs::OpenOptionsExt,
};

pub(super) mod carddav;

fn book(store: &Store) -> Result<&Db> {
    let db = store.connection();
    db.exec(
        "CREATE TABLE IF NOT EXISTS rustbird_contacts(
         id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL COLLATE NOCASE UNIQUE,
         name TEXT NOT NULL, company TEXT NOT NULL, phone TEXT NOT NULL, notes TEXT NOT NULL)",
        &[],
    )?;
    Ok(db)
}

pub fn suggestions(store: &Store) -> Result<Vec<String>> {
    book(store)?.query(
        "SELECT email FROM rustbird_contacts ORDER BY email",
        &[],
        |r| r.text(0),
    )
}

#[derive(Default)]
struct Contact {
    name: String,
    company: String,
    phone: String,
    notes: String,
}

impl Contact {
    fn save(&self, db: &Db, id: i64, email: &str) -> Result<i64> {
        if !valid_address(email) {
            return Err("Escribe una sola dirección, como nombre@ejemplo.es".into());
        }
        for field in [&self.name, &self.company, &self.phone] {
            if field.len() > 1024 || field.chars().any(char::is_control) {
                return Err("El nombre, la empresa y el teléfono deben ocupar una sola línea de hasta 1024 bytes".into());
            }
        }
        if self.notes.len() > 16384 || self.notes.contains('\0') {
            return Err("Usa texto de hasta 16 KiB en las notas".into());
        }
        let params = [
            Text(email),
            Text(&self.name),
            Text(&self.company),
            Text(&self.phone),
            Text(&self.notes),
            Int(id),
        ];
        if id == 0 {
            db.exec(
                "INSERT INTO rustbird_contacts(email,name,company,phone,notes)
                 VALUES(?,?,?,?,?) ON CONFLICT(email) DO NOTHING",
                &params[..5],
            )
            .map(|added| if added == 1 { db.last_id() } else { 0 })
        } else {
            let changed = db.exec(
                "UPDATE OR IGNORE rustbird_contacts SET email=?,name=?,company=?,phone=?,notes=?
                 WHERE id=?",
                &params,
            )?;
            Ok(if changed == 1 { id } else { 0 })
        }
    }
}

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default().trim()
}

fn save(db: &Db, v: &Value) -> Result<i64> {
    let c = Contact {
        name: field(v, "name").into(),
        company: field(v, "company").into(),
        phone: field(v, "phone").into(),
        notes: field(v, "notes").into(),
    };
    let id = c.save(db, v["id"].as_i64().unwrap_or(0), field(v, "email"))?;
    if id == 0 {
        return Err("Esa dirección ya existe o el contacto se eliminó en otra ventana".into());
    }
    Ok(id)
}

pub fn run(store: &Store, ui: impl FnMut(&str, Value) -> Value) -> Result<Option<String>> {
    run_for(store, ui, "", "")
}

/// With a sender, select their existing entry or prefill the new contact form.
pub fn run_for(
    store: &Store,
    mut ui: impl FnMut(&str, Value) -> Value,
    name: &str,
    email: &str,
) -> Result<Option<String>> {
    let db = book(store)?;
    let mut selected = 0;
    let mut edit = Value::Null;
    if !email.is_empty() {
        selected = db
            .query(
                "SELECT id FROM rustbird_contacts WHERE email=?",
                &[Text(email)],
                |r| r.int(0),
            )?
            .pop()
            .unwrap_or(0);
        if selected == 0 {
            edit = json!({"name":if name == email { "" } else { name }, "email":email});
        }
    }
    let mut search = String::new();
    let mut notice = String::new();
    loop {
        let rows = db.query(
            "SELECT id,email,name,company,phone,notes FROM rustbird_contacts ORDER BY name COLLATE NOCASE,email",
            &[],
            |r| json!({"id":r.int(0),"email":r.text(1),"name":r.text(2),
                        "company":r.text(3),"phone":r.text(4),"notes":r.text(5)}),
        )?;
        let reply = ui(
            "contacts",
            json!({"rows":rows,"selected":selected,"search":search,"notice":notice,"edit":edit}),
        );
        selected = reply["id"].as_i64().unwrap_or(0);
        search = field(&reply, "search").into();
        let path = reply["path"].as_str().unwrap_or_default();
        edit = Value::Null;
        let result = match field(&reply, "action") {
            "write" => {
                let row = rows
                    .iter()
                    .find(|r| r["id"] == selected)
                    .ok_or("Contacto desconocido")?;
                return Ok(Some(field(row, "email").into()));
            }
            "save" => save(db, &reply["contact"]).map(|id| {
                selected = id;
                search.clear();
                "Contacto guardado".into()
            }),
            "delete" => db
                .exec("DELETE FROM rustbird_contacts WHERE id=?", &[Int(selected)])
                .map(|_| "Contacto eliminado".into()),
            "import" => import(db, path).map(|report| {
                search.clear();
                format!("Importación · {report}")
            }),
            "export" => {
                export(&rows, path).map(|_| format!("Contactos exportados · {}", rows.len()))
            }
            _ => return Ok(None),
        };
        match result {
            Ok(msg) => notice = msg,
            Err(e) => {
                if reply["action"] == "save" {
                    edit = reply["contact"].clone();
                }
                notice.clear();
                ui("error", json!({"text":e.to_string()}));
            }
        }
    }
}

// UTF-8 vCard 3/4 text fields. Unknown properties (including photos) stay out of the database.
fn unescape(value: &str) -> String {
    let mut chars = value.chars();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        text.push(if c == '\\' {
            match chars.next() {
                Some('N' | 'n') => '\n',
                other => other.unwrap_or('\\'),
            }
        } else {
            c
        });
    }
    text
}

#[derive(Default)]
struct Card {
    contact: Contact,
    emails: Vec<String>,
}

impl Card {
    fn property(&mut self, line: &str) {
        let Some((head, raw)) = line.split_once(':') else {
            return;
        };
        let key = head
            .split(';')
            .next()
            .unwrap_or("")
            .rsplit('.')
            .next()
            .unwrap_or("");
        let text = || unescape(raw.trim());
        match key.to_ascii_uppercase().as_str() {
            "FN" => self.contact.name = text(),
            "N" if self.contact.name.is_empty() => {
                let mut parts = raw.split(';');
                let family = parts.next().unwrap_or("");
                let first = parts.next().unwrap_or("");
                self.contact.name = unescape(&format!("{first} {family}")).trim().into();
            }
            "EMAIL" => self.emails.push(text()),
            "ORG" => self.contact.company = text(),
            "TEL" if self.contact.phone.is_empty() => {
                self.contact.phone = text().trim_start_matches("tel:").into();
            }
            "NOTE" => self.contact.notes = text(),
            _ => {}
        }
    }

    fn insert(self, db: &Db, report: &mut Report, budget: &mut usize) -> Result<()> {
        if self.emails.is_empty() {
            report.skipped += 1;
        }
        for email in self.emails {
            let email = email.trim_start_matches("mailto:");
            if !valid_address(email) {
                report.skipped += 1;
            } else if self.contact.save(db, 0, email)? == 0 {
                report.duplicates += 1;
            } else {
                // Multiple addresses share the text in the file but not in SQLite.
                let c = &self.contact;
                let bytes = c.name.len() + c.company.len() + c.phone.len() + c.notes.len();
                *budget = budget
                    .checked_sub(bytes + email.len() + 64)
                    .ok_or("La libreta resultante supera 16 MiB. Divide el archivo vCard")?;
                report.added += 1;
            }
        }
        Ok(())
    }
}

fn import(db: &Db, path: &str) -> Result<Report> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut input = String::new();
    File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut input)?;
    if input.len() > LIMIT as usize {
        return Err("El archivo vCard supera 16 MiB".into());
    }
    db.write(|| {
        let mut lines = input.trim_start_matches('\u{feff}').lines().peekable();
        let mut report = Report::default();
        let mut budget = LIMIT as usize;
        let mut card = None;
        while let Some(line) = lines.next() {
            let mut line = line.to_owned();
            while lines.peek().is_some_and(|s| s.starts_with([' ', '\t'])) {
                line.push_str(&lines.next().unwrap()[1..]);
            }
            if line.eq_ignore_ascii_case("BEGIN:VCARD") {
                if card.is_some() {
                    return Err("Falta el final de una tarjeta vCard".into());
                }
                card = Some(Card::default());
            } else if line.eq_ignore_ascii_case("END:VCARD") {
                card.take().ok_or("Tarjeta vCard sin inicio")?.insert(
                    db,
                    &mut report,
                    &mut budget,
                )?;
            } else if let Some(c) = &mut card {
                c.property(&line);
            }
        }
        if card.is_some() || report.added + report.duplicates + report.skipped == 0 {
            return Err("El archivo no contiene tarjetas vCard completas".into());
        }
        Ok(report)
    })
}

fn property(out: &mut impl Write, key: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    let escaped = value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace(['\r', '\n'], "\\n");
    let line = format!("{key}:{escaped}");
    let mut tail = line.as_str();
    let mut width = 75;
    while tail.len() > width {
        let split = tail.floor_char_boundary(width);
        write!(out, "{}\r\n ", &tail[..split])?;
        tail = &tail[split..];
        width = 74;
    }
    write!(out, "{tail}\r\n")?;
    Ok(())
}

fn export(rows: &[Value], path: &str) -> Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "El archivo ya existe. Elige otro nombre para exportar la libreta".to_owned()
            } else {
                e.to_string()
            }
        })?;
    let mut out = BufWriter::new(file);
    for row in rows {
        write!(out, "BEGIN:VCARD\r\nVERSION:4.0\r\n")?;
        let name = field(row, "name");
        let email = field(row, "email");
        property(&mut out, "FN", if name.is_empty() { email } else { name })?;
        property(&mut out, "EMAIL", email)?;
        property(&mut out, "TEL;VALUE=text", field(row, "phone"))?;
        property(&mut out, "ORG", field(row, "company"))?;
        property(&mut out, "NOTE", field(row, "notes"))?;
        write!(out, "END:VCARD\r\n")?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}

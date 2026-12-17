//! Local address book. Additional addresses share their contact and its CardDAV identity.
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

// SQLite permits multiple NULLs under a UNIQUE constraint. A contact with
// only a phone number never needs a fake primary email address.
const CREATE_BOOK: &str = "CREATE TABLE IF NOT EXISTS rustbird_contacts(
         id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT COLLATE NOCASE UNIQUE,
         name TEXT NOT NULL, company TEXT NOT NULL, phone TEXT NOT NULL, notes TEXT NOT NULL)";

fn upgrade_book(db: &Db) -> Result<()> {
    let legacy = db.query("PRAGMA table_info(rustbird_contacts)", &[], |r| {
        r.text(1) == "email" && r.int(3) == 1
    })?;
    if !legacy.contains(&true) {
        return Ok(());
    }
    // 0.5.0 required an address. Replace the table in a single transaction,
    // preserving the autoincrement sequence and foreign keys of DAV bindings.
    db.exec("PRAGMA foreign_keys=OFF", &[])?;
    let result = db.write(|| {
        db.exec("DROP VIEW IF EXISTS rustbird_addresses", &[])?;
        db.exec("DROP VIEW IF EXISTS rustbird_contact_book", &[])?;
        let create = CREATE_BOOK.replace("IF NOT EXISTS rustbird_contacts", "contacts_upgrade");
        db.exec(&create, &[])?;
        db.exec(
            "INSERT INTO contacts_upgrade SELECT * FROM rustbird_contacts",
            &[],
        )?;
        db.exec(
            "UPDATE sqlite_sequence SET seq=max(seq,coalesce(
             (SELECT seq FROM sqlite_sequence WHERE name='rustbird_contacts'),0))
             WHERE name='contacts_upgrade'",
            &[],
        )?;
        db.exec("DROP TABLE rustbird_contacts", &[])?;
        db.exec(
            "ALTER TABLE contacts_upgrade RENAME TO rustbird_contacts",
            &[],
        )?;
        if !db
            .query("PRAGMA foreign_key_check", &[], |_| ())?
            .is_empty()
        {
            return Err("Actualización cancelada. Revisa las referencias de los contactos.".into());
        }
        Ok(())
    });
    db.exec("PRAGMA foreign_keys=ON", &[])?;
    result
}
fn book(store: &Store) -> Result<&Db> {
    let db = store.connection();
    db.exec(CREATE_BOOK, &[])?;
    upgrade_book(db)?;
    db.exec(
        "CREATE TABLE IF NOT EXISTS rustbird_contact_emails(
         id INTEGER NOT NULL REFERENCES rustbird_contacts(id) ON DELETE CASCADE,
         position INTEGER NOT NULL, email TEXT NOT NULL COLLATE NOCASE UNIQUE,
         PRIMARY KEY(id,position))",
        &[],
    )?;
    db.exec(
        "CREATE VIEW IF NOT EXISTS rustbird_addresses AS
         SELECT id,email FROM rustbird_contacts WHERE email IS NOT NULL UNION ALL
         SELECT id,email FROM rustbird_contact_emails",
        &[],
    )?;
    // A validated address never contains a newline. Order is significant for DAV digests.
    db.exec(
        "CREATE VIEW IF NOT EXISTS rustbird_contact_book AS
         SELECT c.*, (SELECT group_concat(email,char(10)) FROM (
             SELECT email FROM rustbird_contact_emails WHERE id=c.id ORDER BY position
         )) AS other_emails FROM rustbird_contacts c",
        &[],
    )?;
    Ok(db)
}

pub fn suggestions(store: &Store) -> Result<Vec<String>> {
    book(store)?.query(
        "SELECT email FROM rustbird_addresses ORDER BY email COLLATE NOCASE",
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
    // Called inside a write transaction by the editor, file import and DAV sync.
    fn save(&self, db: &Db, id: i64, email: &str, others: &[String]) -> Result<i64> {
        if email.is_empty() && (self.phone.trim().is_empty() || !others.is_empty()) {
            return Err(
                "Introduce un correo principal o un teléfono sin correos adicionales.".into(),
            );
        }
        let mut seen = std::collections::HashSet::new();
        for address in std::iter::once(email)
            .filter(|s| !s.is_empty())
            .chain(others.iter().map(String::as_str))
        {
            if !valid_address(address) {
                return Err(
                    "Escribe una dirección válida por línea, como nombre@ejemplo.es".into(),
                );
            }
            if !seen.insert(address.to_ascii_lowercase()) {
                return Err("Hay una dirección repetida en la ficha".into());
            }
            if !db
                .query(
                    "SELECT 1 FROM rustbird_addresses WHERE email=? COLLATE NOCASE AND id<>?",
                    &[Text(address), Int(id)],
                    |_| (),
                )?
                .is_empty()
            {
                return Ok(0);
            }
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
        let id = if id == 0 {
            db.exec(
                "INSERT INTO rustbird_contacts(email,name,company,phone,notes)
                 VALUES(nullif(?,''),?,?,?,?)",
                &params[..5],
            )?;
            db.last_id()
        } else {
            if db.exec(
                "UPDATE rustbird_contacts SET email=nullif(?,''),name=?,company=?,phone=?,notes=?
                 WHERE id=?",
                &params,
            )? != 1
            {
                return Ok(0);
            }
            db.exec("DELETE FROM rustbird_contact_emails WHERE id=?", &[Int(id)])?;
            id
        };
        for (index, address) in others.iter().enumerate() {
            db.exec(
                "INSERT INTO rustbird_contact_emails(id,position,email) VALUES(?,?,?)",
                &[Int(id), Int(index as i64), Text(address)],
            )?;
        }
        Ok(id)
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
    let others: Vec<String> = if v["other_emails"].is_null() {
        vec![]
    } else {
        serde_json::from_value(v["other_emails"].clone())?
    };
    let id = db.write(|| {
        c.save(
            db,
            v["id"].as_i64().unwrap_or(0),
            field(v, "email"),
            &others,
        )
    })?;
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
                "SELECT id FROM rustbird_addresses WHERE email=? COLLATE NOCASE",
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
            "SELECT id,email,name,company,phone,notes,other_emails
             FROM rustbird_contact_book ORDER BY name COLLATE NOCASE,email",
            &[],
            |r| {
                json!({"id":r.int(0),"email":r.text(1),"name":r.text(2),
                        "company":r.text(3),"phone":r.text(4),"notes":r.text(5),
                        "other_emails":r.text(6).lines().collect::<Vec<_>>()})
            },
        )?;
        let reply = ui(
            "contacts",
            json!({"rows":rows,"selected":selected,"selected_email":email,
                  "search":search,"notice":notice,"edit":edit}),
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
                if field(row, "email").is_empty() {
                    return Err("La ficha no tiene correo".into());
                }
                let chosen = field(&reply, "email");
                if chosen.is_empty() || chosen == field(row, "email") {
                    return Ok(Some(field(row, "email").into()));
                }
                if !row["other_emails"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e == chosen)
                {
                    return Err("La dirección no pertenece al contacto".into());
                }
                return Ok(Some(chosen.into()));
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

// Grouped properties can have quoted parameter values containing ':' or ';'.
fn delimiter(ch: char) -> impl FnMut(char) -> bool {
    let mut quoted = false;
    move |c| {
        if c == '"' {
            quoted = !quoted;
        }
        !quoted && c == ch
    }
}

#[derive(Default)]
struct Card {
    contact: Contact,
    emails: Vec<String>,
}

impl Card {
    fn property(&mut self, line: &str) {
        let Some((head, raw)) = line.split_once(delimiter(':')) else {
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
            if self.contact.phone.trim().is_empty(){report.skipped+=1;}
            else if !db.query("SELECT 1 FROM rustbird_contacts WHERE email IS NULL AND phone=? AND name=? LIMIT 1",&[Text(&self.contact.phone),Text(&self.contact.name)],|_|())?.is_empty(){report.duplicates+=1;}
            else {self.contact.save(db,0,"",&[])?;report.added+=1;}
        }
        for email in self.emails {
            let email = email.trim_start_matches("mailto:");
            if !valid_address(email) {
                report.skipped += 1;
            } else if self.contact.save(db, 0, email, &[])? == 0 {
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
        property(
            &mut out,
            "FN",
            if !name.is_empty() {
                name
            } else if !email.is_empty() {
                email
            } else {
                field(row, "phone")
            },
        )?;
        property(&mut out, "EMAIL", email)?;
        for extra in row["other_emails"].as_array().unwrap() {
            property(&mut out, "EMAIL", extra.as_str().unwrap())?;
        }
        property(&mut out, "TEL;VALUE=text", field(row, "phone"))?;
        property(&mut out, "ORG", field(row, "company"))?;
        property(&mut out, "NOTE", field(row, "notes"))?;
        write!(out, "END:VCARD\r\n")?;
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}

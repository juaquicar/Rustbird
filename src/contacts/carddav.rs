//! Keep a stable UID even when an address changes. File imports have their
//! own identity and never silently acquire an existing remote binding.
use super::{Card, Contact, book, property, unescape};
use crate::{
    Result,
    sqlite::{
        Row,
        Value::{Int, Text},
    },
    store::Store,
};

fn init(store: &Store) -> Result<()> {
    let db = book(store)?;
    db.exec(
        "CREATE TABLE IF NOT EXISTS card_uids(
        id INTEGER PRIMARY KEY REFERENCES rustbird_contacts(id) ON DELETE CASCADE,
        uid TEXT NOT NULL UNIQUE)",
        &[],
    )?;
    db.exec(
        "INSERT INTO card_uids(id,uid)
        SELECT c.id,lower(hex(randomblob(16)))||'@rustbird.local' FROM rustbird_contacts c
        WHERE NOT EXISTS (SELECT 1 FROM card_uids u WHERE u.id=c.id)",
        &[],
    )?;
    Ok(())
}
const SELECT: &str =
    "SELECT uid,email,name,company,phone,notes FROM rustbird_contacts JOIN card_uids USING(id)";

fn render(row: &Row) -> Result<(String, String)> {
    let uid = row.text(0);
    let mut out = b"BEGIN:VCARD\r\nVERSION:3.0\r\n".to_vec();
    property(&mut out, "UID", &uid)?;
    let name = row.text(2);
    let email = row.text(1);
    property(&mut out, "FN", if name.is_empty() { &email } else { &name })?;
    // vCard 3 requires N. Keep FN as the user's display name without
    // guessing a family name or splitting a compound name.
    out.extend_from_slice(b"N:;;;;\r\n");
    property(&mut out, "EMAIL", &email)?;
    property(&mut out, "ORG", &row.text(3))?;
    property(&mut out, "TEL", &row.text(4))?;
    property(&mut out, "NOTE", &row.text(5))?;
    out.extend_from_slice(b"END:VCARD\r\n");
    Ok((uid, String::from_utf8(out)?))
}

pub(crate) fn dav_entries(store: &Store) -> Result<Vec<(String, String)>> {
    init(store)?;
    store
        .connection()
        .query(SELECT, &[], render)?
        .into_iter()
        .collect()
}
pub(crate) fn dav_item(store: &Store, uid: &str) -> Result<Option<String>> {
    Ok(store
        .connection()
        .query(&format!("{SELECT} WHERE uid=?"), &[Text(uid)], render)?
        .pop()
        .transpose()?
        .map(|(_, body)| body))
}

fn lines(body: &str) -> Result<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for line in body.lines() {
        if line.contains(['\0', '\r']) {
            return Err("vCard no válida".into());
        }
        if let Some(tail) = line.strip_prefix([' ', '\t']) {
            lines.last_mut().ok_or("vCard sin cabecera")?.push_str(tail);
        } else if !line.is_empty() {
            lines.push(line.into());
        }
    }
    if lines.len() < 4
        || !lines[0].eq_ignore_ascii_case("BEGIN:VCARD")
        || !lines.last().unwrap().eq_ignore_ascii_case("END:VCARD")
    {
        return Err("Se necesita una vCard por recurso".into());
    }
    Ok(lines)
}
fn key(line: &str) -> String {
    line.split([';', ':'])
        .next()
        .unwrap_or("")
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}
fn parse(body: &str) -> Result<(String, Card)> {
    let lines = lines(body)?;
    let mut card = Card::default();
    let mut uid = String::new();
    let mut version = false;
    for line in &lines[1..lines.len() - 1] {
        let (header, value) = line.split_once(':').ok_or("Línea vCard incorrecta")?;
        if header
            .to_ascii_uppercase()
            .contains("ENCODING=QUOTED-PRINTABLE")
        {
            return Err("vCard con codificación no compatible".into());
        }
        match key(line).as_str() {
            "BEGIN" | "END" => return Err("Solo se admite una vCard por recurso".into()),
            "VERSION" if !version && matches!(value, "3.0" | "4.0") => version = true,
            "VERSION" => return Err("Versión de vCard no compatible".into()),
            "UID" if uid.is_empty() && !value.trim().is_empty() => uid = unescape(value.trim()),
            "UID" => return Err("UID de contacto ambiguo".into()),
            _ => card.property(line),
        }
    }
    if !version
        || uid.is_empty()
        || uid.len() > 4096
        || uid.chars().any(char::is_control)
        || card.emails.len() != 1
    {
        return Err("Se requiere una vCard 3 o 4 con UID y una dirección".into());
    }
    Ok((uid, card))
}
pub(crate) fn dav_email(body: &str) -> Result<String> {
    Ok(parse(body)?.1.emails[0]
        .trim_start_matches("mailto:")
        .to_owned())
}
pub(crate) fn dav_uid(body: &str) -> Result<String> {
    Ok(parse(body)?.0)
}
pub(crate) fn dav_put(store: &Store, body: &str, expected: Option<&str>) -> Result<String> {
    let (uid, card) = parse(body)?;
    let db = store.connection();
    let old = db
        .query("SELECT id FROM card_uids WHERE uid=?", &[Text(&uid)], |r| {
            r.int(0)
        })?
        .pop();
    if expected != old.map(|_| uid.as_str()) {
        return Err("El contacto ya existe o ha cambiado de identidad".into());
    }
    let id = card.contact.save(
        db,
        old.unwrap_or_default(),
        card.emails[0].trim_start_matches("mailto:"),
    )?;
    if id == 0 {
        return Err("Ya hay un contacto con esa dirección".into());
    }
    if old.is_none() {
        db.exec(
            "INSERT INTO card_uids(id,uid) VALUES(?,?)",
            &[Int(id), Text(&uid)],
        )?;
    }
    Ok(uid)
}
pub(crate) fn dav_remove(store: &Store, uid: &str) -> Result<()> {
    if store.connection().exec(
        "DELETE FROM rustbird_contacts WHERE id=(SELECT id FROM card_uids WHERE uid=?)",
        &[Text(uid)],
    )? != 1
    {
        return Err("El contacto ya no existe".into());
    }
    Ok(())
}

// Overlay the fields represented in the editor on the original vCard.
// Keep photos, secondary phone numbers, addresses and vendor properties.
pub(crate) fn overlay(remote: &str, local: &str) -> Result<String> {
    let (uid, before) = parse(remote)?;
    let (new_uid, after) = parse(local)?;
    if new_uid != uid {
        return Err("Cambio inesperado de UID de contacto".into());
    }
    let Contact {
        name,
        company,
        phone,
        notes,
    } = after.contact;
    let changes = [
        ("FN", before.contact.name, name),
        ("ORG", before.contact.company, company),
        ("TEL", before.contact.phone, phone),
        ("NOTE", before.contact.notes, notes),
        ("EMAIL", before.emails[0].clone(), after.emails[0].clone()),
    ];
    let mut result = remote.lines().map(str::to_string).collect::<Vec<_>>();
    for (field, old, new) in changes {
        if old == new {
            continue;
        }
        let pos = result
            .iter()
            .position(|line| !line.starts_with([' ', '\t']) && key(line) == field);
        let mut header = field.to_string();
        let mut value = new;
        if let Some(i) = pos {
            let (name, old_value) = result[i]
                .split_once(':')
                .ok_or("Campo de contacto incorrecto")?;
            header = name.to_owned();
            if field == "TEL" && old_value.starts_with("tel:") && !value.is_empty() {
                value.insert_str(0, "tel:");
            }
            let mut end = i + 1;
            while end < result.len() && result[end].starts_with([' ', '\t']) {
                end += 1;
            }
            result.drain(i..end);
        }
        let mut bytes = Vec::new();
        property(&mut bytes, &header, &value)?;
        let at = pos
            .or_else(|| {
                result
                    .iter()
                    .rposition(|l| l.eq_ignore_ascii_case("END:VCARD"))
            })
            .ok_or("Final de vCard no válido")?;
        result.splice(at..at, String::from_utf8(bytes)?.lines().map(str::to_owned));
    }
    Ok(result.join("\r\n") + "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:María\r\nUID:stable\r\nEMAIL:m@example.org\r\nPHOTO:cid:photo\r\nTEL;TYPE=cell:tel:123\r\nTEL:456\r\nEND:VCARD\r\n";
    #[test]
    fn stable_identity_and_round_trip_unknown_properties() -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"))?;
        init(&db)?;
        dav_put(&db, RAW, None)?;
        assert!(dav_put(&db, RAW, None).is_err());
        let next = RAW.replace("m@example.org", "new@example.org");
        dav_put(&db, &next, Some("stable"))?;
        let local = dav_item(&db, "stable")?
            .unwrap()
            .replace("TEL:123", "TEL:999")
            .replace("FN:María", "FN:Ana");
        let body = overlay(RAW, &local)?;
        for field in [
            "TEL;TYPE=cell:tel:999",
            "TEL:456",
            "PHOTO:cid:photo",
            "FN:Ana",
            "EMAIL:new@example.org",
        ] {
            assert!(body.contains(field));
        }
        dav_remove(&db, "stable")?;
        assert!(dav_entries(&db)?.is_empty());
        assert!(dav_uid(&(RAW.to_owned() + RAW)).is_err());
        Ok(())
    }
}

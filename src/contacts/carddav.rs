//! Keep a stable UID even when an address changes. File imports have their
//! own identity and never silently acquire an existing remote binding.
use super::{Card, Contact, book, delimiter, property, unescape};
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
const SELECT: &str = "SELECT uid,email,name,company,phone,notes,other_emails
    FROM rustbird_contact_book JOIN card_uids USING(id)";

fn render(row: &Row) -> Result<(String, String)> {
    let uid = row.text(0);
    let mut out = b"BEGIN:VCARD\r\nVERSION:3.0\r\n".to_vec();
    property(&mut out, "UID", &uid)?;
    let name = row.text(2);
    let email = row.text(1);
    let phone = row.text(4);
    property(
        &mut out,
        "FN",
        if !name.is_empty() {
            &name
        } else if !email.is_empty() {
            &email
        } else {
            &phone
        },
    )?;
    // vCard 3 requires N. Keep FN as the user's display name without
    // guessing a family name or splitting a compound name.
    out.extend_from_slice(b"N:;;;;\r\n");
    property(&mut out, "EMAIL", &email)?;
    for other in row.text(6).lines() {
        property(&mut out, "EMAIL", other)?;
    }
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
fn address(value: &str) -> &str {
    if value
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
    {
        &value[7..]
    } else {
        value
    }
}

fn preference(header: &str) -> u8 {
    for param in header.split(delimiter(';')).skip(1) {
        let (key, value) = param.split_once('=').unwrap_or(("TYPE", param));
        let value = value.trim_matches('"');
        if key.eq_ignore_ascii_case("PREF")
            && let Ok(rank @ 1..=100) = value.parse::<u8>()
        {
            return rank;
        }
        if key.eq_ignore_ascii_case("TYPE")
            && value
                .split(',')
                .any(|t| t.trim_matches('"').eq_ignore_ascii_case("pref"))
        {
            return 1;
        }
    }
    101
}

fn parse(body: &str) -> Result<(String, Card)> {
    let lines = lines(body)?;
    let mut card = Card::default();
    let mut uid = String::new();
    let mut version = false;
    let mut preferred = (101, 0);
    let mut addresses = std::collections::HashSet::new();
    for line in &lines[1..lines.len() - 1] {
        let (header, value) = line
            .split_once(delimiter(':'))
            .ok_or("Línea vCard incorrecta")?;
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
            "EMAIL" => {
                let value = unescape(value.trim());
                let email = address(&value);
                if !super::valid_address(email) || !addresses.insert(email.to_ascii_lowercase()) {
                    return Err("Correo no válido o repetido en la vCard".into());
                }
                preferred = preferred.min((preference(header), card.emails.len()));
                card.emails.push(email.into());
            }
            _ => card.property(line),
        }
    }
    if !version
        || uid.is_empty()
        || uid.len() > 4096
        || uid.chars().any(char::is_control)
        || (card.emails.is_empty() && card.contact.phone.trim().is_empty())
    {
        return Err("Se requiere una vCard 3 o 4 con UID y correo o teléfono".into());
    }
    if !card.emails.is_empty() {
        card.emails[..=preferred.1].rotate_right(1);
    }
    Ok((uid, card))
}
pub(crate) fn dav_emails(body: &str) -> Result<Vec<String>> {
    Ok(parse(body)?.1.emails)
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
        card.emails.first().map_or("", String::as_str),
        card.emails.get(1..).unwrap_or_default(),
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

// Move the preference marker only when keeping it would restore the wrong primary.
// Keep all other parameters, including vendor labels and group names.
fn without_preference(header: &str) -> String {
    let mut parameters = header.split(delimiter(';'));
    let mut result = parameters.next().unwrap_or_default().to_owned();
    for param in parameters {
        let (name, value) = param.split_once('=').unwrap_or(("", param));
        if name.eq_ignore_ascii_case("PREF") || param.eq_ignore_ascii_case("PREF") {
            continue;
        }
        if name.eq_ignore_ascii_case("TYPE")
            && value
                .split(',')
                .any(|t| t.trim_matches('"').eq_ignore_ascii_case("PREF"))
        {
            let types: Vec<_> = value
                .split(',')
                .map(|t| t.trim_matches('"'))
                .filter(|t| !t.eq_ignore_ascii_case("PREF"))
                .collect();
            if !types.is_empty() {
                result.push_str(";TYPE=");
                result.push_str(&types.join(","));
            }
        } else {
            result.push(';');
            result.push_str(param);
        }
    }
    result
}

fn overlay_emails(result: &mut Vec<String>, before: &[String], after: &[String]) -> Result<()> {
    use std::collections::{HashMap, HashSet};
    if before == after {
        return Ok(());
    }

    // Only unfold email lines. Leave the original folding of photos and other
    // potentially large fields intact.
    let mut headers = HashMap::new();
    let mut v4 = false;
    let mut at = None;
    let mut physical = std::mem::take(result).into_iter().peekable();
    while let Some(mut line) = physical.next() {
        if line.starts_with([' ', '\t']) {
            result.push(line);
            continue;
        }
        // A fold may even fall inside the group or property name.
        while !line.contains([';', ':'])
            && physical.peek().is_some_and(|s| s.starts_with([' ', '\t']))
        {
            line.push_str(&physical.next().unwrap()[1..]);
        }
        if line.eq_ignore_ascii_case("VERSION:4.0") {
            v4 = true;
        }
        if key(&line) != "EMAIL" {
            result.push(line);
            continue;
        }
        while physical.peek().is_some_and(|s| s.starts_with([' ', '\t'])) {
            line.push_str(&physical.next().unwrap()[1..]);
        }
        let (header, raw) = line
            .split_once(delimiter(':'))
            .ok_or("Correo vCard incorrecto")?;
        let value = unescape(raw.trim());
        let email = address(&value);
        let prefix = &value[..value.len() - email.len()];
        headers.insert(
            email.to_ascii_lowercase(),
            (header.to_owned(), prefix.to_owned()),
        );
        at.get_or_insert(result.len());
    }

    // Match retained addresses first (even if reordered). An edited address
    // inherits the metadata from the slot it replaces, never from a retained one.
    let retained: HashSet<_> = after.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut entries = Vec::new();
    for (index, email) in after.iter().enumerate() {
        let (header, prefix) = headers
            .remove(&email.to_ascii_lowercase())
            .or_else(|| {
                let old = before.get(index)?.to_ascii_lowercase();
                if retained.contains(&old) {
                    None
                } else {
                    headers.remove(&old)
                }
            })
            .unwrap_or_else(|| ("EMAIL".to_owned(), String::new()));
        entries.push((header, prefix + email));
    }
    if entries.is_empty() {
        return Ok(());
    }
    let first = preference(&entries[0].0);
    if entries.iter().any(|(header, _)| preference(header) < first) {
        for (header, _) in &mut entries {
            *header = without_preference(header);
        }
        entries[0]
            .0
            .push_str(if v4 { ";PREF=1" } else { ";TYPE=PREF" });
    }

    let mut bytes = vec![];
    for (header, email) in entries {
        property(&mut bytes, &header, &email)?;
    }
    let at = at
        .or_else(|| {
            result
                .iter()
                .rposition(|l| l.eq_ignore_ascii_case("END:VCARD"))
        })
        .ok_or("Falta el final de la vCard")?;
    result.splice(at..at, String::from_utf8(bytes)?.lines().map(str::to_owned));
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
    ];
    let mut result = remote.lines().map(str::to_string).collect::<Vec<_>>();
    overlay_emails(&mut result, &before.emails, &after.emails)?;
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
            let mut end = i + 1;
            let mut original = result[i].clone();
            while end < result.len() && result[end].starts_with([' ', '\t']) {
                original.push_str(&result[end][1..]);
                end += 1;
            }
            let (name, old_value) = original
                .split_once(delimiter(':'))
                .ok_or("Campo de contacto incorrecto")?;
            header = name.to_owned();
            if field == "TEL" && old_value.starts_with("tel:") && !value.is_empty() {
                value.insert_str(0, "tel:");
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

    const MULTI: &str = concat!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:many\r\nFN:Ana\r\n",
        "item1.EMAIL;TYPE=WORK;X-TEST=\"a:b\":work@example.org\r\n",
        "item1.X-ABLabel:Trabajo\r\n",
        "item2.EMAIL;TYPE=HOME,PREF:mailto:home@\r\n example.org\r\n",
        "item2.X-ABLabel:Casa\r\n",
        "PHOTO;ENCODING=b:YWJj\r\n ZGVm\r\nX-OTHER:sin cambios\r\nEND:VCARD\r\n"
    );

    #[test]
    fn grouped_emails_keep_labels_types_and_photos_on_edit() -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"))?;
        init(&db)?;
        dav_put(&db, MULTI, None)?;
        let local = dav_item(&db, "many")?.unwrap();
        assert_eq!(
            dav_emails(&local)?,
            ["home@example.org", "work@example.org"]
        );
        assert_eq!(overlay(MULTI, &local)?, MULTI);
        let edited = local.replace(
            "work@example.org",
            "new@example.org\r\nEMAIL:third@example.org",
        );
        let body = overlay(MULTI, &edited)?;
        assert_eq!(dav_emails(&body)?, dav_emails(&edited)?);
        let folded = MULTI.replace("item1.EMAIL", "item1.EM\r\n AIL");
        assert_eq!(overlay(&folded, &edited)?, body);
        for field in [
            "item1.EMAIL;TYPE=WORK;X-TEST=\"a:b\":new@example.org",
            "item2.EMAIL;TYPE=HOME,PREF:mailto:home@example.org",
            "item1.X-ABLabel:Trabajo",
            "item2.X-ABLabel:Casa",
            "PHOTO;ENCODING=b:YWJj\r\n ZGVm",
            "X-OTHER:sin cambios",
        ] {
            assert!(body.contains(field), "{field} in {body}");
        }
        let removed = local.replace("EMAIL:home@example.org\r\n", "");
        let result = overlay(MULTI, &removed)?;
        assert_eq!(dav_emails(&result)?, ["work@example.org"]);
        assert!(result.contains("item1.EMAIL;TYPE=WORK"));
        let v4 = MULTI
            .replace("3.0", "4.0")
            .replace("HOME,PREF", "HOME;PREF=1");
        assert_eq!(dav_emails(&v4)?, dav_emails(&local)?);
        let reordered = local
            .replace("home@", "temp@")
            .replace("work@", "home@")
            .replace("temp@", "work@");
        let result = overlay(&v4, &reordered)?;
        assert_eq!(
            dav_emails(&result)?,
            ["work@example.org", "home@example.org"]
        );
        assert!(result.contains("item1.EMAIL;TYPE=WORK"));
        assert!(result.contains("item2.EMAIL;TYPE=HOME"));
        Ok(())
    }

    #[test]
    fn dav_conflicts_with_any_address_leave_both_contacts_intact() -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"))?;
        init(&db)?;
        dav_put(&db, RAW, None)?;
        dav_put(&db, MULTI, None)?;
        let original = dav_entries(&db)?;
        let conflict = MULTI
            .replace("work@example.org", "M@example.org")
            .replace("FN:Ana", "FN:Bad");
        assert!(dav_put(&db, &conflict, Some("many")).is_err());
        assert!(
            dav_put(
                &db,
                &RAW.replace("m@example.org", "WORK@example.org"),
                Some("stable")
            )
            .is_err()
        );
        assert!(dav_uid(&MULTI.replace("work@example.org", "home@example.org")).is_err());
        assert!(dav_uid(&MULTI.replace("work@example.org", "invalid")).is_err());
        assert_eq!(dav_entries(&db)?, original);
        dav_remove(&db, "many")?;
        assert_eq!(super::super::suggestions(&db)?, ["m@example.org"]);
        Ok(())
    }

    #[test]
    fn upgrading_preserves_primary_id_uid_and_single_address_digest() -> Result<()> {
        let store = Store::open(std::path::Path::new(":memory:"))?;
        let db = store.connection();
        db.exec(
            "CREATE TABLE rustbird_contacts(
            id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL COLLATE NOCASE UNIQUE,
            name TEXT NOT NULL, company TEXT NOT NULL, phone TEXT NOT NULL, notes TEXT NOT NULL)",
            &[],
        )?;
        db.exec(
            "INSERT INTO rustbird_contacts VALUES(42,'old@example.org','Ana','','','')",
            &[],
        )?;
        db.exec(
            "CREATE TABLE card_uids(
            id INTEGER PRIMARY KEY REFERENCES rustbird_contacts(id) ON DELETE CASCADE,
            uid TEXT NOT NULL UNIQUE)",
            &[],
        )?;
        db.exec("INSERT INTO card_uids VALUES(42,'legacy')", &[])?;
        let original = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:legacy\r\nFN:Ana\r\nN:;;;;\r\nEMAIL:old@example.org\r\nEND:VCARD\r\n";
        assert_eq!(
            dav_entries(&store)?,
            [("legacy".to_owned(), original.to_owned())]
        );
        let updated = original.replace("END:VCARD", "EMAIL:new@example.org\r\nEND:VCARD");
        db.write(|| dav_put(&store, &updated, Some("legacy")))?;
        assert_eq!(
            dav_item(&store, "legacy")?.as_deref(),
            Some(updated.as_str())
        );
        assert_eq!(
            db.query("SELECT id FROM rustbird_addresses ORDER BY id", &[], |r| r
                .int(0))?,
            [42, 42]
        );
        Ok(())
    }
}

//! Per-account filters for new Inbox arrivals. Rules are stored together so the
//! order and the full set of actions change atomically on Save.
use crate::{
    Result,
    mail::Mail,
    sqlite::Value::{Int, Text},
    store::Store,
};
use serde_json::{Value, json};

const KEY: &str = "local-inbox-rules/v1";

fn load(store: &Store) -> Result<Vec<Value>> {
    let saved = store.setting(KEY)?;
    if saved.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(serde_json::from_str(&saved)?)
    }
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn validate(row: &Value) -> Result<()> {
    for (field, limit) in [("name", 100), ("needle", 256)] {
        let s = text(row, field);
        if s.trim().is_empty() || s.chars().any(char::is_control) || s.chars().count() > limit {
            return Err("Escribe un nombre y un texto de búsqueda válidos".into());
        }
    }
    if !matches!(
        text(row, "field"),
        "sender" | "subject" | "recipient" | "body"
    ) || !["enabled", "read", "star"]
        .iter()
        .all(|key| row[key].is_boolean())
        || !row["folder"].is_string()
        || text(row, "folder").starts_with("local-imap-")
        || (row["folder"] == "" && row["read"] != true && row["star"] != true)
    {
        return Err("Elige una condición y al menos una acción para cada filtro".into());
    }
    Ok(())
}

fn save(store: &Store, rules: &[Value]) -> Result<()> {
    let folders = store.folders()?;
    for row in rules {
        validate(row)?;
        let folder = text(row, "folder");
        if !matches!(folder, "" | "archive") && !folders.iter().any(|(id, _)| id == folder) {
            return Err("La carpeta de destino del filtro no existe en esta cuenta".into());
        }
    }
    store.configure(&[(KEY, &serde_json::to_string(rules)?)])
}

pub fn run(store: &Store, ui: fn(&str, Value) -> Value) -> Result<()> {
    let mut folders = store.folders()?;
    folders.retain(|(key, _)| !key.starts_with("local-imap-"));
    folders.insert(0, ("archive".into(), "Archivo".into()));
    let answer = ui(
        "rules",
        json!({
            "rows":load(store)?, "account":store.setting("email")?, "folders":folders
        }),
    );
    if let Some(rows) = answer["rows"].as_array() {
        save(store, rows)?;
    }
    Ok(())
}

/// Called after insert, inside the existing receive transaction. A message
/// keeps all server flags. Matched flags accumulate, the first move wins.
pub(crate) fn incoming(store: &Store, id: i64, mail: &Mail) -> Result<()> {
    let rules = load(store)?;
    let (mut read, mut star, mut destination) = (false, false, "");
    // In particular, never allocate a lowercase copy of a multi-MiB body
    // unless at least one active rule tests the body.
    let mut sender = None;
    let mut recipient = None;
    let mut subject = None;
    let mut body = None;
    for rule in &rules {
        if rule["enabled"] != true || validate(rule).is_err() {
            continue;
        }
        let haystack = match text(rule, "field") {
            "sender" => sender.get_or_insert_with(|| mail.sender.to_lowercase()),
            "subject" => subject.get_or_insert_with(|| mail.subject.to_lowercase()),
            "recipient" => {
                recipient.get_or_insert_with(|| format!("{}\n{}", mail.to, mail.cc).to_lowercase())
            }
            "body" => body.get_or_insert_with(|| mail.body.to_lowercase()),
            _ => continue,
        };
        if !haystack.contains(&text(rule, "needle").trim().to_lowercase()) {
            continue;
        }
        read |= rule["read"] == true;
        star |= rule["star"] == true;
        if destination.is_empty() {
            destination = text(rule, "folder");
        }
    }
    if read || star || !destination.is_empty() {
        // Recheck the target at delivery time. A stale folder must not hide
        // new mail. Only the local copy changes.
        store.connection().exec(
            "UPDATE mail SET seen=seen OR ?1, star=star OR ?2,
             folder=CASE WHEN ?3='archive' OR EXISTS(SELECT 1 FROM local_folders WHERE key=?3)
                         THEN ?3 ELSE folder END
             WHERE id=?4 AND folder='inbox'",
            &[
                Int(read.into()),
                Int(star.into()),
                Text(destination),
                Int(id),
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const RAW: &[u8] = b"From: Ana <ana@example.org>\r\nTo: equipo@example.org\r\n\
        Cc: Luci <luci@example.org>\r\nSubject: =?UTF-8?Q?Reuni=C3=B3n?=\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\r\nOrden del dia\r\n";

    fn account() -> Store {
        Store::open(Path::new(":memory:")).unwrap()
    }

    fn rule(field: &str, needle: &str, folder: &str) -> Value {
        json!({"name":"Prueba", "enabled":true, "field":field, "needle":needle,
               "folder":folder,"read":false, "star":false})
    }

    #[test]
    fn moves_once_combines_flags_and_keeps_original_message() -> Result<()> {
        let db = account();
        let target = db.ensure_folder("Trabajo/Equipo")?;
        let mut disabled = rule("sender", "@EXAMPLE.ORG", "archive");
        disabled["enabled"] = json!(false);
        let move_rule = rule("subject", "REUNIÓN", &target);
        let mut read = rule("recipient", "Luci@", "archive");
        read["read"] = json!(true);
        let mut star = rule("body", "ORDEN DEL", "");
        star["star"] = json!(true);
        save(&db, &[disabled, move_rule, read, star])?;
        assert!(db.receive(RAW, false, false)?);
        assert!(!db.receive(RAW, false, false)?);
        assert_eq!(db.unread()?, 0);
        let items = db.list(&target, "", 0)?;
        assert_eq!(items.len(), 1);
        assert!(items[0].read && items[0].starred);
        assert_eq!(db.raw(items[0].id)?, RAW);
        assert!(db.list("archive", "", 0)?.is_empty());
        Ok(())
    }

    #[test]
    fn only_filters_new_inbox_mail_in_configured_account() -> Result<()> {
        let db = account();
        save(&db, &[rule("sender", "ANA@", "archive")])?;
        let other = account();
        other.receive(RAW, false, false)?;
        assert_eq!(other.unread()?, 1);
        let folder = db.ensure_folder("IMAP/Otra")?;
        db.receive_into(RAW, false, false, &folder)?;
        assert_eq!(db.list(&folder, "", 0)?.len(), 1);
        db.receive(RAW, true, true)?;
        let archived = db.list("archive", "", 0)?;
        assert!(archived[0].read && archived[0].starred);
        db.receive(b"From: otro@example.org\n\nAviso", false, false)?;
        assert_eq!(db.unread()?, 1);
        save(&db, &[])?;
        db.receive(b"From: ana@example.org\n\nOtro", false, false)?;
        assert_eq!(db.unread()?, 2);
        Ok(())
    }

    #[test]
    fn manager_saves_only_local_destinations_and_cancel_keeps_rules() -> Result<()> {
        let db = account();
        db.configure(&[("email", "ana@example.org")])?;
        db.ensure_folder("Equipo")?;
        db.map_folders("example.org", &[("Sent".into(), "Enviados".into())])?;
        run(&db, |cmd, data| {
            assert_eq!(cmd, "rules");
            assert_eq!(data["account"], "ana@example.org");
            assert_eq!(data["rows"], json!([]));
            assert_eq!(data["folders"].as_array().unwrap().len(), 2);
            assert_eq!(data["folders"][1][1], "Equipo");
            json!({"rows":[rule("sender", "@example.org", data["folders"][1][0].as_str().unwrap())]})
        })?;
        run(&db, |_, data| {
            assert_eq!(data["rows"].as_array().unwrap().len(), 1);
            json!({})
        })?;
        db.receive(RAW, false, false)?;
        let key = db.ensure_folder("Equipo")?;
        assert_eq!(db.list(&key, "", 0)?.len(), 1);
        Ok(())
    }

    #[test]
    fn rejects_invalid_rules_without_replacing_saved_set() -> Result<()> {
        let db = account();
        let valid = rule("recipient", "equipo@", "archive");
        save(&db, std::slice::from_ref(&valid))?;
        for invalid in [
            rule("subject", "   ", "archive"),
            rule("sender", "uno\ndos", "archive"),
            rule("body", &"x".repeat(257), "archive"),
            rule("subject", "x", ""),
            rule("subject", "x", "trash"),
            rule("subject", "x", "local-missing"),
            rule("attachment", "x", "archive"),
        ] {
            assert!(save(&db, &[valid.clone(), invalid]).is_err());
            assert_eq!(load(&db)?, vec![valid.clone()]);
        }
        Ok(())
    }
}

//! Account-local, manually refreshed RSS and Atom subscriptions. The Qt adapter
//! supplies passive text fields. Nothing in an article triggers another request.
use crate::{
    Result,
    mail::{encoded, text_part},
    sqlite::Value::{Int, Text},
    store::Store,
};
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};

fn init(db: &Store) -> Result<()> {
    db.connection().exec(
        "CREATE TABLE IF NOT EXISTS rustbird_feeds(
         url TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, folder TEXT NOT NULL UNIQUE,
         checked INTEGER NOT NULL DEFAULT 0)",
        &[],
    )?;
    Ok(())
}

fn subscriptions(db: &Store) -> Result<Vec<Value>> {
    db.connection().query(
        "SELECT url, name, folder, checked FROM rustbird_feeds ORDER BY name COLLATE NOCASE",
        &[],
        |r| json!({"url":r.text(0), "name":r.text(1), "folder":r.text(2), "checked":r.int(3)}),
    )
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

fn subscribe(db: &Store, name: &str, url: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 100
        || matches!(name, "." | "..")
        || name.contains('/')
        || name.chars().any(char::is_control)
    {
        return Err("Escribe un nombre de fuente sin barras ni saltos de línea".into());
    }
    // Qt parses and canonicalizes the URL on entry and verifies it again just
    // before each request. Require a fully encoded HTTPS URL here as well.
    let authority = url
        .strip_prefix("https://")
        .unwrap_or_default()
        .split(['/', '?'])
        .next()
        .unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || url.contains(['#', '\\'])
        || url.len() > 4096
        || !url.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("Se necesita una dirección HTTPS sin credenciales".into());
    }
    db.connection().write(|| {
        let folder = db.ensure_folder(&format!("Fuentes/{name}"))?;
        if db.connection().exec(
            "INSERT INTO rustbird_feeds(url,name,folder) VALUES(?,?,?) ON CONFLICT DO NOTHING",
            &[Text(url), Text(name), Text(&folder)],
        )? != 1
        {
            return Err("Ya hay una suscripción con ese nombre o esa dirección".into());
        }
        Ok(())
    })
}

fn identity(url: &str, item: &Value) -> String {
    let mut hash = blake3::Hasher::new_derive_key("rustbird feed item v1");
    hash.update(url.as_bytes());
    let guid = text(item, "id").trim();
    let link = text(item, "link").trim();
    if !guid.is_empty() {
        hash.update(b"\0guid\0").update(guid.as_bytes());
    } else if !link.is_empty() {
        hash.update(b"\0link\0").update(link.as_bytes());
    } else {
        hash.update(b"\0text\0")
            .update(text(item, "title").as_bytes())
            .update(b"\0")
            .update(text(item, "body").as_bytes());
    }
    format!("{}@feeds.rustbird.invalid", hash.finalize())
}

fn article(name: &str, item: &Value, id: &str) -> Result<Vec<u8>> {
    let mut title = text(item, "title")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        title = "(Sin título)".into();
    }
    title.truncate(title.floor_char_boundary(1024.min(title.len())));
    let mut body = text(item, "body").trim().to_owned();
    let link = text(item, "link");
    if !link.is_empty() {
        body.push_str("\n\n");
        body.push_str(link);
    }
    let date = item["stamp"]
        .as_i64()
        .and_then(|n| OffsetDateTime::from_unix_timestamp(n).ok())
        .filter(|t| t.year() >= 1900)
        .unwrap_or_else(OffsetDateTime::now_utc);
    let mut raw = format!(
        "Date: {}\r\nMessage-ID: <{id}>\r\nFrom: {} <feed@rustbird.invalid>\r\n\
         Subject: {}\r\nMIME-Version: 1.0\r\n",
        date.format(&Rfc2822)?,
        encoded(name),
        encoded(&title)
    );
    text_part(&mut raw, "plain", &body);
    Ok(raw.into_bytes())
}

fn store_articles(db: &Store, source: &Value, items: &[Value]) -> Result<usize> {
    let url = text(source, "url");
    let mut added = 0;
    // Feed order is usually newest first. Insert older entries first to make
    // messages with missing or identical timestamps sort naturally.
    for item in items.iter().rev() {
        if text(item, "title").trim().is_empty() && text(item, "body").trim().is_empty() {
            continue;
        }
        let id = identity(url, item);
        // Reuse the message index. Edits to the text of an already seen GUID
        // must not create another article or reset the user's read flag.
        if !db
            .connection()
            .query(
                "SELECT 1 FROM links WHERE message=? LIMIT 1",
                &[Text(&id)],
                |_| (),
            )?
            .is_empty()
        {
            continue;
        }
        let raw = article(text(source, "name"), item, &id)?;
        added += usize::from(db.receive_into(&raw, false, false, text(source, "folder"))?);
    }
    db.connection().exec(
        "UPDATE rustbird_feeds SET checked=? WHERE url=?",
        &[Int(OffsetDateTime::now_utc().unix_timestamp()), Text(url)],
    )?;
    Ok(added)
}

/// Return the folder to open when the user chooses Leer entradas.
pub fn run(db: &Store, ui: fn(&str, Value) -> Value) -> Result<Option<String>> {
    init(db)?;
    let mut selected = String::new();
    let mut notice = String::new();
    loop {
        let sources = subscriptions(db)?;
        let answer = ui(
            "feeds",
            json!({
                "rows":sources, "selected":selected, "notice":notice, "account":db.setting("email")?
            }),
        );
        let action = text(&answer, "action");
        if action.is_empty() {
            return Ok(None);
        }
        selected = text(&answer, "url").to_owned();
        if action == "add" {
            notice = match subscribe(db, text(&answer, "name"), &selected) {
                Ok(()) => "Fuente guardada. Pulsa Actualizar para descargar las entradas.".into(),
                Err(e) => e.to_string(),
            };
            continue;
        }
        let source = sources
            .iter()
            .find(|row| row["url"] == selected)
            .ok_or("La suscripción ya no existe")?;
        notice = match action {
            "open" => return Ok(Some(text(source, "folder").to_owned())),
            "remove" => {
                db.connection()
                    .exec("DELETE FROM rustbird_feeds WHERE url=?", &[Text(&selected)])?;
                "Suscripción eliminada. Se conservan las entradas locales.".into()
            }
            "update" => {
                let items = answer["entries"]
                    .as_array()
                    .ok_or("Faltan las entradas de la fuente")?;
                let added = store_articles(db, source, items)?;
                format!(
                    "Entradas nuevas en Fuentes/{} · {added}",
                    text(source, "name")
                )
            }
            _ => return Err("Acción de fuente desconocida".into()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const URL: &str = "https://example.org/actualidad.xml";

    fn account() -> Store {
        let db = Store::open(Path::new(":memory:")).unwrap();
        init(&db).unwrap();
        db
    }

    #[test]
    fn only_distinct_named_https_sources_are_saved() -> Result<()> {
        let db = account();
        for url in [
            "file:///tmp/sample",
            "http://example.org",
            "https:///feed",
            "https://id:secret@example.org/",
            "https://x/\r\nHeader: 1",
        ] {
            assert!(subscribe(&db, "Diario", url).is_err());
        }
        assert!(subscribe(&db, "../Carpeta", URL).is_err());
        subscribe(&db, "Diario", URL)?;
        assert!(subscribe(&db, "Otro", URL).is_err());
        assert!(subscribe(&db, "Diario", "https://example.org/news").is_err());
        assert_eq!(subscriptions(&db)?.len(), 1);
        assert!(subscriptions(&account())?.is_empty());
        assert_eq!(db.folders()?.len(), 1);
        assert_eq!(db.folders()?[0].1, "Fuentes/Diario");
        Ok(())
    }

    #[test]
    fn guid_link_and_content_deduplication_preserve_local_state() -> Result<()> {
        let db = account();
        subscribe(&db, "Ciencia y café", URL)?;
        let source = &subscriptions(&db)?[0];
        let folder = text(source, "folder");
        let mut items = vec![
            json!({"id":"art1","title":"Café\r\nBcc: other@example.org","body":"Texto\n<img src='x'>","stamp":1700000000}),
            json!({"link":"https://example.org/dos","title":"Dos","body":"Segunda noticia"}),
            json!({"title":"Tres","body":"Tercera noticia"}),
        ];
        assert_eq!(store_articles(&db, source, &items)?, 3);
        let first = &db.list(folder, "asunto:cafe", 0)?[0];
        assert!(!first.read && !first.attached);
        assert_eq!(first.date, 1700000000);
        let plain = db.get(first.id)?;
        assert!(plain.html.is_none() && plain.bcc.is_empty());
        assert!(plain.body.contains("<img src='x'>"));
        assert!(db.list("inbox", "", 0)?.is_empty());
        db.action(first.id, "read")?;
        items[0]["body"] = json!("Versión nueva");
        items[1]["title"] = json!("Título corregido");
        assert_eq!(store_articles(&db, source, &items)?, 0);
        assert!(db.list(folder, "asunto:cafe", 0)?[0].read);
        subscribe(&db, "Otra", "https://example.org/otra.xml")?;
        assert_eq!(store_articles(&db, &subscriptions(&db)?[1], &items)?, 3);
        Ok(())
    }

    #[test]
    fn unsubscribe_retains_articles_and_open_returns_local_key() -> Result<()> {
        let db = account();
        subscribe(&db, "Noticias", URL)?;
        let entry = json!({"title":"Resumen","body":"Noticia"});
        store_articles(&db, &subscriptions(&db)?[0], &[entry])?;
        let key = run(&db, |_, _| json!({"action":"open","url":URL}))?.unwrap();
        run(&db, |_, data| {
            if data["rows"].as_array().unwrap().is_empty() {
                json!({})
            } else {
                json!({"action":"remove","url":URL})
            }
        })?;
        assert!(subscriptions(&db)?.is_empty());
        assert_eq!(db.list(&key, "", 0)?.len(), 1);
        Ok(())
    }
}

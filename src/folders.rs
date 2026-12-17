//! Map an IMAP name to a local folder without taking over a user's folder or
//! mixing mail from different servers that happen to use the same display name.
use crate::{Result, sqlite::Value::Text, store::Store};

impl Store {
    fn prepare_remote(&self) -> Result<()> {
        self.connection().exec(
            "CREATE TABLE IF NOT EXISTS imap_folders(
            key TEXT PRIMARY KEY REFERENCES local_folders(key) ON DELETE CASCADE,
            server TEXT NOT NULL, wire TEXT NOT NULL, UNIQUE(server,wire))",
            &[],
        )?;
        Ok(())
    }

    pub fn map_folders(&self, server: &str, entries: &[(String, String)]) -> Result<usize> {
        self.prepare_remote()?;
        let db = self.connection();
        db.write(|| {
            let mut mapped = 0;
            for (wire, display) in entries {
                let display = display.replace(" / ", "/");
                if wire.eq_ignore_ascii_case("INBOX")
                    || wire.is_empty()
                    || wire.chars().any(char::is_control)
                    || display.len() > 4000
                    || display.chars().any(char::is_control)
                    || display
                        .split('/')
                        .any(|p| matches!(p.trim(), "" | "." | ".."))
                {
                    continue;
                }
                // A rename keeps the local key so references in rules, sent
                // preferences, hashes and downloads remain valid. Recreating
                // the old name later must allocate an independent key.
                if !db
                    .query(
                        "SELECT 1 FROM imap_folders WHERE server=? AND wire=?",
                        &[Text(server), Text(wire)],
                        |_| (),
                    )?
                    .is_empty()
                {
                    mapped += 1;
                    continue;
                }
                let hash =
                    blake3::hash(&[server.as_bytes(), b"\0", wire.as_bytes()].concat()).to_hex();
                let mut key = format!("local-imap-{hash}");
                let mut suffix = 1;
                while !db
                    .query(
                        "SELECT 1 FROM local_folders WHERE key=?",
                        &[Text(&key)],
                        |_| (),
                    )?
                    .is_empty()
                {
                    suffix += 1;
                    key = format!("local-imap-{hash}-{suffix}");
                }
                let title = format!("IMAP/{display}");
                let mut name = title.clone();
                let mut index = 1;
                loop {
                    if db.exec(
                        "INSERT OR IGNORE INTO local_folders(key,name) VALUES(?,?)",
                        &[Text(&key), Text(&name)],
                    )? == 1
                    {
                        break;
                    }
                    index += 1;
                    name = format!("{title} ({index})");
                }
                db.exec(
                    "INSERT INTO imap_folders VALUES(?,?,?)",
                    &[Text(&key), Text(server), Text(wire)],
                )?;
                mapped += 1;
            }
            Ok(mapped)
        })
    }

    pub fn wire_name(&self, server: &str, key: &str) -> Result<Option<String>> {
        if !key.starts_with("local-imap-") {
            return Ok(None);
        }
        self.prepare_remote()?;
        let wire = self
            .connection()
            .query(
                "SELECT wire FROM imap_folders WHERE server=? AND key=?",
                &[Text(server), Text(key)],
                |r| r.text(0),
            )?
            .pop()
            .ok_or("La carpeta pertenece a otro servidor IMAP")?;
        Ok(Some(wire))
    }
}
impl Store {
    pub fn has_server_folders(&self, server: &str) -> Result<bool> {
        self.prepare_remote()?;
        Ok(!self
            .connection()
            .query(
                "SELECT 1 FROM imap_folders WHERE server=? LIMIT 1",
                &[Text(server)],
                |_| (),
            )?
            .is_empty())
    }

    pub fn server_folders(&self, server: &str) -> Result<Vec<(String, String)>> {
        self.prepare_remote()?;
        self.connection().query(
            "SELECT key,name FROM imap_folders JOIN local_folders USING(key)
            WHERE server=? ORDER BY name COLLATE NOCASE",
            &[Text(server)],
            |r| (r.text(0), r.text(1)),
        )
    }
}

#[test]
fn separate_imports_and_duplicate_display_names() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"))?;
    let local = db.ensure_folder("IMAP/Personal")?;
    assert!(!db.has_server_folders("first")?);
    let entries = vec![
        ("A".into(), "Personal".into()),
        ("B".into(), "Personal".into()),
        ("c".into(), "..".into()),
        ("INBOX".into(), "Inbox".into()),
    ];
    for _ in 0..2 {
        assert_eq!(db.map_folders("first", &entries)?, 2);
    }
    assert!(db.wire_name("first", &local)?.is_none());
    assert!(db.has_server_folders("first")?);
    assert!(!db.has_server_folders("second")?);
    let folders = db.folders()?;
    assert_eq!(folders.len(), 3);
    assert_eq!(db.wire_name("first", &folders[1].0)?.unwrap(), "A");
    assert_eq!(db.wire_name("first", &folders[2].0)?.unwrap(), "B");
    assert!(db.wire_name("second", &folders[2].0).is_err());
    Ok(())
}

impl Store {
    /// Count all and unread items in a physical folder without loading bodies.
    pub fn folder_stats(&self, folder: &str) -> Result<(i64, i64)> {
        let condition = match folder {
            "starred" => "star=1 AND folder!='trash'",
            "all" => "folder!='trash'",
            "outbox" => "folder IN ('outbox','sending')",
            _ => "folder=?",
        };
        let mut args = Vec::new();
        if condition == "folder=?" {
            args.push(Text(folder))
        }
        let sql = format!("SELECT count(*),coalesce(sum(1-seen),0) FROM mail WHERE {condition}");
        Ok(self
            .connection()
            .query(&sql, &args, |r| (r.int(0), r.int(1)))?[0])
    }

    /// The caller passes a display path, including virtual parents. instr
    /// makes literal percent, underscore and accents safe in folder names.
    pub fn read_subtree(&self, name: &str) -> Result<i32> {
        if name.is_empty() {
            return Err("Carpeta desconocida".into());
        }
        self.connection().exec(
            "UPDATE mail SET seen=1 WHERE seen=0 AND folder IN
                (SELECT key FROM local_folders WHERE name=? OR instr(name,?||'/')=1)",
            &[Text(name), Text(name)],
        )
    }
    pub fn startup_folder(&self, standard: &[(&str, &str)]) -> Result<String> {
        let id = self.setting("startup_folder")?;
        if standard.iter().any(|(key, _)| *key == id)
            || (id.starts_with("local-") && self.folders()?.iter().any(|(key, _)| *key == id))
        {
            Ok(id)
        } else {
            Ok("inbox".into())
        }
    }
}
#[test]
fn parent_counts_and_mark_read_use_literal_folder_paths() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"))?;
    let mut keys = vec![];
    for folder in ["A%_", "A%_/Hijo", "A%_/Hijo/Otro", "A%_B", "Abc/Hijo"] {
        let key = db.ensure_folder(folder)?;
        db.receive_into(b"Subject: Unread\n\nPrimer correo", false, true, &key)?;
        db.receive_into(b"Subject: Seen\n\nSegundo correo", true, false, &key)?;
        keys.push(key);
    }
    assert_eq!(db.folder_stats("all")?, (10, 5));
    assert_eq!(db.read_subtree("A%_")?, 3);
    assert_eq!(db.folder_stats("starred")?, (5, 2));
    assert_eq!(db.folder_stats(&keys[2])?, (2, 0));
    assert_eq!(db.folder_stats(&keys[3])?, (2, 1));
    assert_eq!(db.read_subtree("A%_")?, 0);
    assert!(db.read_subtree("").is_err());
    Ok(())
}
#[test]
fn startup_folder_ignores_invalid_or_ephemeral_keys() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"))?;
    let folders = [("inbox", "Recibidos"), ("sent", "Enviados")];
    let local = db.ensure_folder("Trabajo")?;
    for (key, want) in [
        ("thread-9", "inbox"),
        ("local-unknown", "inbox"),
        ("sent", "sent"),
        (local.as_str(), local.as_str()),
    ] {
        db.configure(&[("startup_folder", key)])?;
        assert_eq!(db.startup_folder(&folders)?, want);
    }
    Ok(())
}

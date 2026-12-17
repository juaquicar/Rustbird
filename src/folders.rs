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
                let hash =
                    blake3::hash(&[server.as_bytes(), b"\0", wire.as_bytes()].concat()).to_hex();
                let key = format!("local-imap-{hash}");
                let title = format!("IMAP/{display}");
                let mut name = title.clone();
                let mut index = 1;
                loop {
                    db.exec(
                        "INSERT OR IGNORE INTO local_folders(key,name) VALUES(?,?)",
                        &[Text(&key), Text(&name)],
                    )?;
                    if !db
                        .query(
                            "SELECT 1 FROM local_folders WHERE key=?",
                            &[Text(&key)],
                            |_| (),
                        )?
                        .is_empty()
                    {
                        break;
                    }
                    index += 1;
                    name = format!("{title} ({index})");
                }
                db.exec(
                    "INSERT INTO imap_folders VALUES(?,?,?) ON CONFLICT(key) DO NOTHING",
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
    let folders = db.folders()?;
    assert_eq!(folders.len(), 3);
    assert_eq!(db.wire_name("first", &folders[1].0)?.unwrap(), "A");
    assert_eq!(db.wire_name("first", &folders[2].0)?.unwrap(), "B");
    assert!(db.wire_name("second", &folders[2].0).is_err());
    Ok(())
}

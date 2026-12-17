use crate::{
    MAX_MESSAGE, Result,
    mail::{self, Mail},
    sqlite::{Db, Value::*},
};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

pub struct Store(Db);
#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    pub folder: String,
    pub sender: String,
    pub recipient: String,
    pub subject: String,
    pub preview: String,
    pub date: i64,
    pub read: bool,
    pub starred: bool,
    pub attached: bool,
}
#[derive(Default, Debug)]
pub struct Report {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
}
impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} nuevos · {} duplicados · {} omitidos",
            self.added, self.duplicates, self.skipped
        )
    }
}
pub const PAGE: i64 = 40;
impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Db::open(path)?;
        db.exec("PRAGMA journal_mode=WAL", &[])?;
        db.exec("PRAGMA foreign_keys=ON", &[])?;
        let version = db.query("PRAGMA user_version", &[], |r| r.int(0))?[0];
        if version > 2 {
            return Err("Perfil de una versión posterior".into());
        }
        if version == 0 {
            db.write(|| {
                for sql in [
                "CREATE TABLE mail(id INTEGER PRIMARY KEY AUTOINCREMENT,hash BLOB UNIQUE NOT NULL,
                   folder TEXT NOT NULL, sender TEXT, recipient TEXT, subject TEXT, preview TEXT,
                   stamp INTEGER, seen INTEGER, star INTEGER, attached INTEGER, previous TEXT)",
                "CREATE INDEX by_folder ON mail(folder,stamp DESC,id DESC)",
                "CREATE INDEX by_date ON mail(stamp DESC,id DESC)",
                "CREATE INDEX unread ON mail(folder,seen)",
                "CREATE INDEX starred ON mail(star,stamp DESC,id DESC)",
                "CREATE TABLE source(id INTEGER PRIMARY KEY REFERENCES mail ON DELETE CASCADE, raw BLOB NOT NULL)",
                "CREATE VIRTUAL TABLE search USING fts5(sender,recipient,subject,body,tokenize='unicode61 remove_diacritics 2')",
                "CREATE TRIGGER removed AFTER DELETE ON mail BEGIN DELETE FROM search WHERE rowid=old.id; END",
                "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                "PRAGMA user_version=1"
                ] {
                    db.exec(sql,&[])?;
                }
                Ok(())
            })?;
        }
        if version < 2 {
            db.write(|| {
                db.exec(
                    "CREATE TABLE attachments(id INTEGER REFERENCES mail ON DELETE CASCADE,
                         position INTEGER, name TEXT, size INTEGER, PRIMARY KEY(id,position))",
                    &[],
                )?;
                let ids = db.query("SELECT id FROM mail WHERE attached=1", &[], |r| r.int(0))?;
                for id in ids {
                    let raw = db.query("SELECT raw FROM source WHERE id=?", &[Int(id)], |r| {
                        r.bytes(0)
                    })?;
                    let raw = raw.first().ok_or("Falta el mensaje en la base de datos")?;
                    Self::index_files(&db, id, &mail::parse(raw)?)?;
                }
                db.exec("PRAGMA user_version=2", &[])?;
                Ok(())
            })?;
        }
        Ok(Self(db))
    }
    pub fn setting(&self, key: &str) -> Result<String> {
        Ok(self
            .0
            .query(
                "SELECT value FROM settings WHERE key=?",
                &[Text(key)],
                |r| r.text(0),
            )?
            .pop()
            .unwrap_or_default())
    }
    pub fn configure(&self, pairs: &[(&str, &str)]) -> Result<()> {
        self.0.write(|| {
            for (key, value) in pairs {
                self.0.exec(
                    "INSERT OR REPLACE INTO settings VALUES(?,?)",
                    &[Text(key), Text(value)],
                )?;
            }
            Ok(())
        })
    }

    fn insert(&self, raw: &[u8], m: &Mail, folder: &str) -> Result<Option<i64>> {
        let hash = blake3::hash(raw);
        let recipient = if m.cc.is_empty() {
            m.to.clone()
        } else {
            format!("{} · Cc {}", m.to, m.cc)
        };
        let preview = m
            .body
            .chars()
            .take(180)
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let added=self.0.exec(
            "INSERT INTO mail(hash,folder,sender,recipient,subject,preview,stamp,seen,star,attached)
             VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(hash) DO NOTHING",
            &[
                Bytes(hash.as_bytes()),
                Text(folder),
                Text(&m.sender),
                Text(&recipient),
                Text(&m.subject),
                Text(&preview),
                Int(m.date),
                Int(i64::from(m.read || folder!="inbox")),
                Int(m.starred.into()),
                Int((!m.files.is_empty()).into()),
            ],
        )?;
        if added == 0 {
            return Ok(None);
        }
        let id = self.0.last_id();
        self.0
            .exec("INSERT INTO source VALUES(?,?)", &[Int(id), Bytes(raw)])?;
        self.0.exec(
            "INSERT INTO search(rowid,sender,recipient,subject,body) VALUES(?,?,?,?,?)",
            &[
                Int(id),
                Text(&m.sender),
                Text(&recipient),
                Text(&m.subject),
                Text(&m.body),
            ],
        )?;
        Self::index_files(&self.0, id, m)?;
        Ok(Some(id))
    }
    fn index_files(db: &Db, id: i64, m: &Mail) -> Result<()> {
        for (pos, f) in m.files.iter().enumerate() {
            db.exec(
                "INSERT INTO attachments VALUES(?,?,?,?)",
                &[
                    Int(id),
                    Int(pos as i64),
                    Text(&f.name),
                    Int(f.data.len() as i64),
                ],
            )?;
        }
        Ok(())
    }
    // Reading the preview never loads the original BLOB or decodes an attachment.
    pub fn preview(&self, item: &Item) -> Result<(String, Vec<String>)> {
        let mut body = self
            .0
            .query(
                "SELECT substr(body,1,256001) FROM search WHERE rowid=?",
                &[Int(item.id)],
                |r| r.text(0),
            )?
            .pop()
            .ok_or("Mensaje no encontrado")?;
        if body.len() > 256_000 {
            body.truncate(body.floor_char_boundary(256_000));
            body.push_str("\n\n[Vista recortada. Exporta el EML para leer el resto.]");
        }
        let files = if item.attached {
            self.0.query(
                "SELECT name,size FROM attachments WHERE id=? ORDER BY position",
                &[Int(item.id)],
                |r| format!("{}  ·  {} bytes", r.text(0), r.int(1)),
            )?
        } else {
            Vec::new()
        };
        Ok((body, files))
    }
    pub fn save(&self, raw: &[u8], folder: &str, replace_draft: Option<i64>) -> Result<i64> {
        let m = mail::parse(raw)?;
        self.0.write(|| {
            if let Some(id) = replace_draft
                && self.0.exec(
                    "DELETE FROM mail WHERE id=? AND folder='drafts'",
                    &[Int(id)],
                )? == 0
            {
                return Err("El borrador ha cambiado en otra ventana".into());
            }
            self.insert(raw, &m, folder)?
                .ok_or_else(|| "Mensaje ya guardado".into())
        })
    }
    pub fn mark_sent(&self, draft: i64) -> Result<()> {
        if self.0.exec(
            "UPDATE mail SET folder='sent' WHERE id=? AND folder='drafts'",
            &[Int(draft)],
        )? != 1
        {
            return Err("No se encontró el borrador enviado".into());
        }
        Ok(())
    }
    pub fn receive(&self, raw: &[u8], read: bool, starred: bool) -> Result<bool> {
        let mut m = mail::parse(raw)?;
        m.read = read;
        m.starred = starred;
        self.0
            .write(|| Ok(self.insert(raw, &m, "inbox")?.is_some()))
    }

    pub fn raw(&self, id: i64) -> Result<Vec<u8>> {
        self.0
            .query("SELECT raw FROM source WHERE id=?", &[Int(id)], |r| {
                r.bytes(0)
            })?
            .pop()
            .ok_or_else(|| "Mensaje no encontrado".into())
    }
    pub fn get(&self, id: i64) -> Result<Mail> {
        mail::parse(&self.raw(id)?)
    }
    pub fn action(&self, id: i64, op: &str) -> Result<()> {
        let sql = match op {
            "star" => "UPDATE mail SET star=1-star WHERE id=?",
            "read" => "UPDATE mail SET seen=1 WHERE id=?",
            "unread" => "UPDATE mail SET seen=0 WHERE id=?",
            "archive" => "UPDATE mail SET folder='archive' WHERE id=? AND folder='inbox'",
            "trash" => {
                "UPDATE mail SET previous=folder,folder='trash' WHERE id=? AND folder!='trash'"
            }
            "restore" => {
                "UPDATE mail SET folder=CASE WHEN folder='trash' THEN coalesce(previous,'inbox') ELSE 'inbox' END,previous=NULL WHERE id=? AND folder IN ('trash','archive')"
            }
            _ => return Err("Acción desconocida".into()),
        };
        self.0.exec(sql, &[Int(id)])?;
        Ok(())
    }
    pub fn unread(&self) -> Result<i64> {
        Ok(self.0.query(
            "SELECT count(*) FROM mail WHERE folder='inbox' AND seen=0",
            &[],
            |r| r.int(0),
        )?[0])
    }
    pub fn list(&self, folder: &str, query: &str, page: i64) -> Result<Vec<Item>> {
        let mut sql = String::from(
            "SELECT id,folder,sender,recipient,subject,preview,stamp,seen,star,attached FROM mail WHERE ",
        );
        let mut params = Vec::new();
        match folder {
            "all" => sql.push_str("folder!='trash'"),
            "starred" => sql.push_str("star=1 AND folder!='trash'"),
            _ => {
                sql.push_str("folder=?");
                params.push(Text(folder))
            }
        }
        let lower = query.to_lowercase();
        if lower.len() > 2048 {
            return Err("Consulta demasiado larga".into());
        }
        // Quote user terms for FTS5, including phrases. Boolean operators are
        // generated here, never interpreted directly from the input.
        let mut groups = Vec::new();
        let mut include = Vec::new();
        let mut exclude = Vec::new();
        let mut quoted = false;
        for word in lower
            .split(|ch: char| {
                if ch == '"' {
                    quoted = !quoted;
                }
                ch.is_whitespace() && !quoted
            })
            .filter(|s| !s.is_empty())
        {
            if word == "|" {
                if !include.is_empty() {
                    groups.push(include.join(" AND "));
                    include.clear();
                }
                continue;
            }
            let (negative, term) = word.strip_prefix('-').map_or((false, word), |v| (true, v));
            let flag = match term {
                "es:pendiente" | "is:unread" => Some(("seen", false)),
                "es:leido" | "es:leído" | "is:read" => Some(("seen", true)),
                "con:adjunto" | "has:attachment" => Some(("attached", true)),
                "sin:adjunto" => Some(("attached", false)),
                "es:destacado" => Some(("star", true)),
                _ => None,
            };
            if let Some((field, on)) = flag {
                sql.push_str(&format!(" AND {field}={}", u8::from(on != negative)));
                continue;
            }
            let (field, value) = match term.split_once(':') {
                Some(("de" | "from", s)) => ("sender:", s),
                Some(("asunto" | "subject", s)) => ("subject:", s),
                Some(("para" | "to", s)) => ("recipient:", s),
                Some(("texto" | "body", s)) => ("body:", s),
                _ => ("", term),
            };
            if value.chars().any(char::is_alphanumeric) {
                let prefix = if value.ends_with('"') { "" } else { "*" };
                let term = format!(
                    "{field}\"{}\"{prefix}",
                    value.trim_matches('"').replace('"', "\"\"")
                );
                if negative {
                    exclude.push(term)
                } else {
                    include.push(term)
                }
            }
        }
        if !include.is_empty() {
            groups.push(include.join(" AND "));
        }
        let expression = groups.join(" OR ");
        let negative = exclude.join(" OR ");
        if !expression.is_empty() {
            sql.push_str(" AND id IN (SELECT rowid FROM search WHERE search MATCH ?)");
            params.push(Text(&expression));
        }
        if !negative.is_empty() {
            sql.push_str(" AND id NOT IN (SELECT rowid FROM search WHERE search MATCH ?)");
            params.push(Text(&negative));
        }
        sql.push_str(" ORDER BY stamp DESC,id DESC LIMIT ? OFFSET ?");
        params.extend([Int(PAGE + 1), Int(page.saturating_mul(PAGE))]);
        self.0.query(&sql, &params, |r| Item {
            id: r.int(0),
            folder: r.text(1),
            sender: r.text(2),
            recipient: r.text(3),
            subject: r.text(4),
            preview: r.text(5),
            date: r.int(6),
            read: r.int(7) != 0,
            starred: r.int(8) != 0,
            attached: r.int(9) != 0,
        })
    }

    pub fn import_file(&self, path: &Path) -> Result<Report> {
        self.import(BufReader::new(File::open(path)?))
    }
    // A single atomic import. Stream each record, including mboxrd unescaping,
    // with an upper bound even for a malformed file without newline characters.
    pub fn import(&self, mut source: impl BufRead) -> Result<Report> {
        self.0.write(|| {
            let mut report = Report::default();
            let mut raw = Vec::new();
            let mut line = Vec::new();
            let mut first = true;
            let mut mbox = false;
            loop {
                line.clear();
                let n = source
                    .by_ref()
                    .take(MAX_MESSAGE as u64 + 1)
                    .read_until(b'\n', &mut line)?;
                let separator = line.starts_with(b"From ")
                    && (first || mbox)
                    && (line.starts_with(b"From - ")
                        || (line.contains(&b':') && line.split(|&v| v == b' ').count() >= 6));
                if first {
                    mbox = separator;
                    first = false
                }
                if separator || n == 0 {
                    if !raw.is_empty() {
                        match mail::parse(&raw) {
                            Ok(m) if !m.expunged => {
                                if self.insert(&raw, &m, "inbox")?.is_some() {
                                    report.added += 1
                                } else {
                                    report.duplicates += 1
                                }
                            }
                            _ => report.skipped += 1,
                        }
                        raw.clear();
                    }
                    if n == 0 {
                        break;
                    }
                    continue;
                }
                if raw.len() + n > MAX_MESSAGE {
                    return Err("Mensaje superior a 32 MiB. Se ha revertido la importación".into());
                }
                let escaped = mbox
                    && line.starts_with(b">")
                    && line
                        .iter()
                        .position(|v| *v != b'>')
                        .is_some_and(|i| line[i..].starts_with(b"From "));
                raw.extend_from_slice(&line[usize::from(escaped)..]);
            }
            if report.added + report.duplicates + report.skipped == 0 {
                return Err("Archivo vacío".into());
            }
            Ok(report)
        })
    }
}

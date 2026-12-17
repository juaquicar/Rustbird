//! Build a local thread from Message-ID and In-Reply-To. Use identifiers
//! rather than subjects to avoid grouping unrelated mail with similar titles.
use crate::{
    Result,
    mail::{self, Mail},
    sqlite::{Db, Value::*},
};

pub(crate) fn upgrade(db: &Db) -> Result<()> {
    db.write(|| {
        db.exec(
            "ALTER TABLE mail ADD COLUMN tags INTEGER NOT NULL DEFAULT 0",
            &[],
        )?;
        db.exec(
            "CREATE TABLE links(id INTEGER PRIMARY KEY REFERENCES mail ON DELETE CASCADE,
                 message TEXT NOT NULL,parent TEXT NOT NULL,html INTEGER NOT NULL)",
            &[],
        )?;
        db.exec(
            "CREATE INDEX link_message ON links(message) WHERE message!=''",
            &[],
        )?;
        db.exec(
            "CREATE INDEX link_parent ON links(parent) WHERE parent!=''",
            &[],
        )?;
        // Load at most one source blob at a time, even on large older profiles.
        let mut after = 0;
        loop {
            let ids = db.query(
                "SELECT id FROM mail WHERE id>? ORDER BY id LIMIT 256",
                &[Int(after)],
                |r| r.int(0),
            )?;
            if ids.is_empty() {
                break;
            }
            for id in ids {
                let raw = db
                    .query("SELECT raw FROM source WHERE id=?", &[Int(id)], |r| {
                        r.bytes(0)
                    })?
                    .pop()
                    .ok_or("Falta el mensaje original")?;
                let mail = mail::parse(&raw).unwrap_or_default();
                index(db, id, &mail)?;
                after = id;
            }
        }
        db.exec("PRAGMA user_version=3", &[])?;
        Ok(())
    })
}

pub(crate) fn index(db: &Db, id: i64, m: &Mail) -> Result<()> {
    fn token(value: &str) -> &str {
        let text = value.trim();
        if text.is_empty()
            || text.len() > 998
            || text.contains(['<', '>'])
            || text.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            ""
        } else {
            text
        }
    }
    db.exec(
        "INSERT INTO links VALUES(?,?,?,?)",
        &[
            Int(id),
            Text(token(&m.message_id)),
            Text(token(&m.parent)),
            Int(m.html.is_some().into()),
        ],
    )?;
    Ok(())
}

// UNION deduplicates cycles. Empty IDs never connect two otherwise unrelated
// messages. Siblings are discoverable even if their parent has not arrived yet.
pub(crate) const THREAD: &str = "id IN (
 WITH RECURSIVE names(value) AS (
   SELECT message FROM links WHERE id=? AND message!=''
   UNION SELECT parent FROM links WHERE id=? AND parent!=''
   UNION SELECT parent FROM links JOIN names ON message=value WHERE message!='' AND parent!=''
   UNION SELECT message FROM links JOIN names ON parent=value WHERE parent!='' AND message!=''
 )
 SELECT id FROM links WHERE message!='' AND message IN names
 UNION SELECT id FROM links WHERE parent!='' AND parent IN names
 UNION SELECT ?
) AND folder!='trash'";

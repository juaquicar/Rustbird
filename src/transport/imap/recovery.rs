//! A UIDVALIDITY change invalidates every old UID. Stage exact matches until
//! the whole new UID range has been examined. A second copy can be on a later
//! page. Neither an imported message nor a Message-ID can establish identity.
use super::{Account, Flags, Mailbox, Result, Store, flags, server_key};
use crate::sqlite::Value::{Bytes, Int, Text};

pub(super) struct Recovery {
    marker: String,
}

impl Recovery {
    pub(super) fn begin(
        db: &Store,
        account: &Account,
        mailbox: &Mailbox,
        validity: u32,
        key: &str,
    ) -> Result<Option<Self>> {
        let marker = format!("relink/{key}");
        match db.setting(&marker)?.as_str() {
            "pending" => return Ok(Some(Self { marker })),
            "complete" => return Ok(None),
            _ => {}
        }
        let scope = [
            Text(server_key(account)?),
            Text(&account.email),
            Text(mailbox.wire),
            Text(mailbox.local),
            Int(validity.into()),
        ];
        let conn = db.connection();
        if conn
            .query(
                "SELECT 1 FROM imap_links l JOIN mail m ON m.id=l.id AND m.folder=l.folder
             WHERE l.server=? AND l.account=? AND l.mailbox=? AND l.folder=? AND l.validity!=?
             LIMIT 1",
                &scope,
                |_| (),
            )?
            .is_empty()
        {
            return Ok(None);
        }
        conn.write(|| {
            if !db.setting(&marker)?.is_empty() {
                return Err("Otra sincronización está actualizando la carpeta".into());
            }
            conn.exec(
                "CREATE TABLE IF NOT EXISTS imap_relinks(
                    id INTEGER PRIMARY KEY REFERENCES imap_links(id) ON DELETE CASCADE,
                    scan TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL,
                    seen INTEGER NOT NULL, star INTEGER NOT NULL,
                    target INTEGER, remote_seen INTEGER, remote_star INTEGER)", &[],
            )?;
            conn.exec(
                "INSERT OR REPLACE INTO imap_relinks(id,scan,validity,uid,seen,star)
                 SELECT l.id,?6,l.validity,l.uid,m.seen,m.star
                 FROM imap_links l JOIN mail m ON m.id=l.id AND m.folder=l.folder
                 WHERE l.server=?1 AND l.account=?2 AND l.mailbox=?3 AND l.folder=?4 AND l.validity!=?5",
                &[Text(server_key(account)?), Text(&account.email), Text(mailbox.wire),
                  Text(mailbox.local), Int(validity.into()), Text(&marker)],
            )?;
            // Older versions might have downloaded part of this generation.
            // Revisit even the first page before trusting a unique match.
            conn.exec(
                "INSERT OR REPLACE INTO settings VALUES(?, 'pending'), (?, '0:0')",
                &[Text(&marker),Text(key)],
            )?;
            Ok(Some(Self { marker }))
        })
    }

    pub(super) fn observe(
        &self,
        db: &Store,
        folder: &str,
        raw: &[u8],
        uid: u32,
        remote: Flags,
    ) -> Result<()> {
        let hash = Store::message_hash(raw, folder);
        // Re-observing the same UID after a crash is safe. Zero means that
        // distinct UIDs had identical MIME bytes and remains ambiguous.
        db.connection().exec(
            "UPDATE imap_relinks SET target=CASE WHEN target IS NULL OR target=?1 THEN ?1 ELSE 0 END,
                 remote_seen=?2, remote_star=?3
             WHERE scan=?4 AND id=(
                SELECT m.id FROM mail m JOIN source s ON s.id=m.id
                WHERE m.hash=?5 AND s.raw=?6)",
            &[Int(uid.into()),Int(remote.read.into()),Int(remote.starred.into()),
              Text(&self.marker),Bytes(hash.as_bytes()),Bytes(raw)],
        )?;
        Ok(())
    }

    pub(super) fn finish(
        self,
        db: &Store,
        account: &Account,
        mailbox: &Mailbox,
        validity: u32,
    ) -> Result<()> {
        let conn = db.connection();
        conn.write(|| {
            // Validate the original identity and local flags under the write
            // lock. Leave moved, changed, missing and ambiguous mail intact.
            let matches = conn.query(
                "SELECT r.id,r.target,r.remote_seen,r.remote_star
                 FROM imap_relinks r JOIN imap_links l ON l.id=r.id JOIN mail m ON m.id=r.id
                 WHERE r.scan=? AND r.target>0 AND l.server=? AND l.account=?
                   AND l.mailbox=? AND l.folder=? AND m.folder=l.folder
                   AND r.validity=l.validity AND r.uid=l.uid AND r.seen=m.seen AND r.star=m.star",
                &[
                    Text(&self.marker),
                    Text(server_key(account)?),
                    Text(&account.email),
                    Text(mailbox.wire),
                    Text(mailbox.local),
                ],
                |r| {
                    (
                        r.int(0),
                        r.int(1),
                        Flags {
                            read: r.int(2) != 0,
                            starred: r.int(3) != 0,
                        },
                    )
                },
            )?;
            for (id, uid, remote) in matches {
                conn.exec(
                    "UPDATE imap_links SET validity=?,uid=? WHERE id=?",
                    &[Int(validity.into()), Int(uid), Int(id)],
                )?;
                // Old pending flags belong to the previous generation. Record
                // the two sides independently, without overwriting either.
                flags::remember(db, id, remote)?;
            }
            conn.exec(
                "DELETE FROM imap_relinks WHERE scan=?",
                &[Text(&self.marker)],
            )?;
            conn.exec(
                "UPDATE settings SET value='complete' WHERE key=?",
                &[Text(&self.marker)],
            )?;
            Ok(())
        })
    }
}

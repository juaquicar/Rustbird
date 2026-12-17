//! An explicit flag operation targets a single message from a prior IMAP
//! download. Neither a Message-ID header nor a matching local hash is proof
//! that an existing message belongs to the current account and mailbox.
use super::{Account, Result, Store, command, folders::Mailbox, imap};
use crate::sqlite::Value::{Int, Text};
use std::io::{BufReader, Read, Write};

const MISSING: &str = "El mensaje no tiene un vínculo IMAP con esta cuenta y carpeta";
const STALE: &str = "Ha cambiado UIDVALIDITY. El vínculo IMAP del mensaje ya no es válido";
const NO_FLAGS: &str = "El servidor no confirmó el UID y las marcas del mensaje";

pub(super) fn init(db: &Store) -> Result<()> {
    db.connection().exec(
        "CREATE TABLE IF NOT EXISTS imap_links(
            id INTEGER PRIMARY KEY REFERENCES mail(id) ON DELETE CASCADE,
            server TEXT NOT NULL, account TEXT NOT NULL, mailbox TEXT NOT NULL, folder TEXT NOT NULL,
            validity INTEGER NOT NULL, uid INTEGER NOT NULL,
            UNIQUE(server, account, mailbox, validity, uid))",
        &[],
    )?;
    Ok(())
}

// Only called after a new insert. A duplicate (including a local import)
// must never acquire a different server identity on a subsequent sync.
pub(super) fn record(
    db: &Store,
    account: &Account,
    mailbox: &Mailbox,
    raw: &[u8],
    validity: u32,
    uid: u32,
) -> Result<()> {
    let id = db.received_id(raw, mailbox.local)?.ok_or(MISSING)?;
    // Inbox rules may already have moved the new message. Keep the original
    // destination so the link stays inactive until the message is restored.
    let linked = db.connection().exec(
        "INSERT INTO imap_links(id,server,account,mailbox,folder,validity,uid)
         VALUES(?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
        &[
            Int(id),
            Text(imap::server_key(account)?),
            Text(&account.email),
            Text(mailbox.wire),
            Text(mailbox.local),
            Int(validity.into()),
            Int(uid.into()),
        ],
    )?;
    if linked != 1 {
        return Err("No se pudo asociar el correo a un UID IMAP único".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Flags {
    pub(super) read: bool,
    pub(super) starred: bool,
}

impl Flags {
    pub(super) fn parse(line: &str, uid: u32) -> Result<Option<Self>> {
        let Some((seq, attrs)) = line
            .strip_prefix("* ")
            .and_then(|s| s.split_once(" FETCH ("))
        else {
            return Ok(None);
        };
        if !seq.parse::<u32>().is_ok_and(|n| n > 0) {
            return Err(NO_FLAGS.into());
        }
        let attrs = attrs.strip_suffix(')').ok_or(NO_FLAGS)?;
        let Some((before, rest)) = attrs.split_once("FLAGS (") else {
            return Ok(None);
        };
        let (flags, after) = rest.split_once(')').ok_or(NO_FLAGS)?;
        if (!before.is_empty() && !before.ends_with(' '))
            || (!after.is_empty() && !after.starts_with(' '))
        {
            return Err(NO_FLAGS.into());
        }
        // A custom flag can itself be called UID. Search only attributes
        // outside the flag list, allowing UID either before or after FLAGS.
        let mut words = before
            .split_ascii_whitespace()
            .chain(after.split_ascii_whitespace());
        if !words.any(|s| s == "UID") || words.next().and_then(|s| s.parse().ok()) != Some(uid) {
            return Ok(None);
        }
        if words.any(|s| s == "UID" || s == "FLAGS") {
            return Err(NO_FLAGS.into());
        }
        let has = |name| flags.split_ascii_whitespace().any(|s| s == name);
        Ok(Some(Self {
            read: has("\\SEEN"),
            starred: has("\\FLAGGED"),
        }))
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Link {
    id: i64,
    wire: String,
    folder: String,
    validity: u32,
    uid: u32,
    local: Flags,
}

impl Link {
    pub(super) fn load(db: &Store, account: &Account, id: i64) -> Result<Self> {
        if db
            .connection()
            .query(
                "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='imap_links'",
                &[],
                |_| (),
            )?
            .is_empty()
        {
            return Err(MISSING.into());
        }
        let result = db.connection().query(
            "SELECT l.mailbox,l.folder,l.validity,l.uid,m.seen,m.star
             FROM imap_links l JOIN mail m ON m.id=l.id AND m.folder=l.folder
             WHERE l.id=? AND l.server=? AND l.account=?
               AND l.validity BETWEEN 1 AND 4294967295 AND l.uid BETWEEN 1 AND 4294967295",
            &[
                Int(id),
                Text(imap::server_key(account)?),
                Text(&account.email),
            ],
            |r| Self {
                id,
                wire: r.text(0),
                folder: r.text(1),
                validity: r.int(2) as u32,
                uid: r.int(3) as u32,
                local: Flags {
                    read: r.int(4) != 0,
                    starred: r.int(5) != 0,
                },
            },
        )?;
        result.into_iter().next().ok_or_else(|| MISSING.into())
    }

    fn check_local(&self, db: &Store, account: &Account) -> Result<()> {
        if Self::load(db, account, self.id)? != *self {
            return Err("El mensaje local ha cambiado. Vuelve a comprobar sus marcas".into());
        }
        Ok(())
    }

    fn open(
        &self,
        io: &mut BufReader<impl Read + Write>,
        account: &Account,
        writable: bool,
    ) -> Result<Flags> {
        let mailbox = if self.wire == "INBOX" && self.folder == "inbox" {
            Mailbox::INBOX
        } else {
            Mailbox::remote(&self.wire, &self.folder)?
        };
        imap::authenticate(io, account)?;
        let info = imap::imap(io, 2, &mailbox.select(writable))?;
        if imap::validity(&info)? != Some(self.validity) {
            return Err(STALE.into());
        }
        if writable && !info.iter().any(|s| s.starts_with("R2 OK [READ-WRITE]")) {
            return Err("El servidor no permite cambiar marcas en esta carpeta".into());
        }
        let current = self.read(io, 3)?;
        if writable
            && let Some(allowed) = info
                .iter()
                .find_map(|s| s.strip_prefix("* OK [PERMANENTFLAGS ("))
        {
            let (flags, _) = allowed.split_once(")]").ok_or(NO_FLAGS)?;
            let can_store = |name| flags.split_ascii_whitespace().any(|s| s == name);
            if (self.local.read != current.read && !can_store("\\SEEN"))
                || (self.local.starred != current.starred && !can_store("\\FLAGGED"))
            {
                return Err(
                    "El servidor no permite guardar estas marcas de forma permanente".into(),
                );
            }
        }
        Ok(current)
    }

    fn read(&self, io: &mut BufReader<impl Read + Write>, tag: usize) -> Result<Flags> {
        let rows = imap::imap(io, tag, &format!("UID FETCH {} (UID FLAGS)", self.uid))?;
        imap::check_validity(&rows, self.validity)?;
        let mut found = None;
        for row in rows {
            if let Some(flags) = Flags::parse(&row, self.uid)?
                && found.replace(flags).is_some()
            {
                return Err(NO_FLAGS.into());
            }
        }
        found.ok_or_else(|| NO_FLAGS.into())
    }

    pub(super) fn pull(
        &self,
        io: &mut BufReader<impl Read + Write>,
        db: &Store,
        account: &Account,
    ) -> Result<()> {
        let remote = self.open(io, account, false)?;
        let _ = command(io, "END LOGOUT");
        db.connection().write(|| {
            self.check_local(db, account)?;
            db.connection().exec(
                "UPDATE mail SET seen=?,star=? WHERE id=?",
                &[
                    Int(remote.read.into()),
                    Int(remote.starred.into()),
                    Int(self.id),
                ],
            )?;
            Ok(())
        })
    }

    pub(super) fn push(
        &self,
        io: &mut BufReader<impl Read + Write>,
        db: &Store,
        account: &Account,
    ) -> Result<()> {
        let remote = self.open(io, account, true)?;
        self.check_local(db, account)?;
        let mut tag = 4;
        // Never replace the flag set. This preserves \Answered, \Deleted,
        // keywords and any other flags, including concurrent server changes.
        for (want, op) in [(true, "+"), (false, "-")] {
            let mut delta = Vec::new();
            if self.local.read != remote.read && self.local.read == want {
                delta.push("\\Seen");
            }
            if self.local.starred != remote.starred && self.local.starred == want {
                delta.push("\\Flagged");
            }
            if !delta.is_empty() {
                let cmd = format!(
                    "UID STORE {} {op}FLAGS.SILENT ({})",
                    self.uid,
                    delta.join(" ")
                );
                let rows = imap::imap(io, tag, &cmd)
                    .map_err(|_| "Cambio IMAP sin confirmar. Vuelve a consultar las marcas")?;
                imap::check_validity(&rows, self.validity)?;
                tag += 1;
            }
        }
        if tag > 4 && self.read(io, tag)? != self.local {
            return Err("El servidor no confirmó el cambio de marcas".into());
        }
        let _ = command(io, "END LOGOUT");
        Ok(())
    }
}

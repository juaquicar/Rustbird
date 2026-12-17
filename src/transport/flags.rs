//! An explicit flag operation targets a single message from a prior IMAP
//! download. Neither a Message-ID header nor a matching local hash is proof
//! that an existing message belongs to the current account and mailbox.
use super::{Account, Result, Store, command, folders::Mailbox, imap};
use crate::sqlite::Value::{Int, Text};
use std::io::{BufReader, Read, Write};

const MISSING: &str = "El mensaje no tiene un vínculo IMAP con esta cuenta y carpeta";
pub(super) const STALE: &str =
    "Ha cambiado UIDVALIDITY. El vínculo IMAP del mensaje ya no es válido";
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
    // Rules can change a newly received message immediately. Track the two
    // sides separately so the first automatic pass never exports a rule.
    db.connection().exec(
        "CREATE TABLE IF NOT EXISTS imap_baselines(
            id INTEGER PRIMARY KEY REFERENCES imap_links(id) ON DELETE CASCADE,
            local_seen INTEGER NOT NULL, local_star INTEGER NOT NULL,
            remote_seen INTEGER NOT NULL, remote_star INTEGER NOT NULL)",
        &[],
    )?;
    Ok(())
}

pub(super) fn remember(db: &Store, id: i64, remote: Flags) -> Result<()> {
    let rows = db.connection().exec(
        "INSERT OR REPLACE INTO imap_baselines
         SELECT id,seen,star,?,? FROM mail WHERE id=?",
        &[Int(remote.read.into()), Int(remote.starred.into()), Int(id)],
    )?;
    if rows != 1 {
        return Err(MISSING.into());
    }
    Ok(())
}

/// COPYUID can establish a destination link ahead of the download cursor.
/// Skip the known UID individually so intervening mail is still downloaded.
pub(super) fn known(
    db: &Store,
    account: &Account,
    mailbox: &Mailbox,
    validity: u32,
    uid: u32,
) -> Result<bool> {
    let rows = db.connection().query(
        "SELECT 1 FROM imap_links WHERE server=? AND account=? AND mailbox=?
         AND folder=? AND validity=? AND uid=?",
        &[
            Text(imap::server_key(account)?),
            Text(&account.email),
            Text(mailbox.wire),
            Text(mailbox.local),
            Int(validity.into()),
            Int(uid.into()),
        ],
        |_| (),
    )?;
    Ok(!rows.is_empty())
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
    remote: Flags,
) -> Result<()> {
    let id = db.received_id(raw, mailbox.local)?.ok_or(MISSING)?;
    // Inbox rules may already have moved the new message. Keep the original
    // destination so the link stays inactive until the message is restored.
    db.connection().write(|| {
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
        remember(db, id, remote)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Flags {
    pub(super) read: bool,
    pub(super) starred: bool,
}

pub(super) fn permissions(info: &[String]) -> Result<Flags> {
    let writable = imap::writable(info, 2);
    let mut allowed = Flags {
        read: writable,
        starred: writable,
    };
    for row in info
        .iter()
        .filter_map(|s| s.strip_prefix("* OK [PERMANENTFLAGS"))
    {
        let flags = row
            .strip_prefix(" (")
            .and_then(|s| s.split_once(")]"))
            .ok_or("PERMANENTFLAGS incorrecto")?
            .0;
        allowed.read &= flags.split_ascii_whitespace().any(|f| f == "\\SEEN");
        allowed.starred &= flags.split_ascii_whitespace().any(|f| f == "\\FLAGGED");
    }
    Ok(allowed)
}

impl Flags {
    pub(super) fn parse(line: &str, uid: u32) -> Result<Option<Self>> {
        Ok(Self::from_fetch(line)?.and_then(|(found, flags)| (found == uid).then_some(flags)))
    }

    pub(super) fn from_fetch(line: &str) -> Result<Option<(u32, Self)>> {
        let Some((seq, attrs)) = line
            .strip_prefix("* ")
            .and_then(|s| s.split_once(" FETCH ("))
        else {
            return Ok(None);
        };
        if imap::positive(seq).is_none() {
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
        if !words.any(|s| s == "UID") {
            return Ok(None);
        }
        let uid = words.next().and_then(imap::positive).ok_or(NO_FLAGS)?;
        if words.any(|s| s == "UID" || s == "FLAGS") {
            return Err(NO_FLAGS.into());
        }
        let has = |name| flags.split_ascii_whitespace().any(|s| s == name);
        Ok(Some((
            uid,
            Self {
                read: has("\\SEEN"),
                starred: has("\\FLAGGED"),
            },
        )))
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Link {
    pub(super) id: i64,
    pub(super) wire: String,
    pub(super) folder: String,
    pub(super) validity: u32,
    pub(super) uid: u32,
    pub(super) local: Flags,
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

    pub(super) fn check_local(&self, db: &Store, account: &Account) -> Result<()> {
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
        if writable && !imap::writable(&info, 2) {
            return Err("El servidor no permite cambiar marcas en esta carpeta".into());
        }
        let current = self.read(io, 3)?;
        if writable {
            let allowed = permissions(&info)?;
            if (self.local.read != current.read && !allowed.read)
                || (self.local.starred != current.starred && !allowed.starred)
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
        init(db)?;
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
            remember(db, self.id, remote)
        })
    }

    pub(super) fn push(
        &self,
        io: &mut BufReader<impl Read + Write>,
        db: &Store,
        account: &Account,
    ) -> Result<()> {
        init(db)?;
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
        db.connection().write(|| {
            self.check_local(db, account)?;
            remember(db, self.id, self.local)
        })
    }
}

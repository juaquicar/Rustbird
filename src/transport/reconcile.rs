//! Optional reconciliation is separate from the read-only download path.
//! Only a UID bound to this exact account, folder and UIDVALIDITY can change.
//! A missing UID needs a second, explicit SEARCH before retiring its link.
use super::{
    Account, Result, Store, command,
    flags::{self, Flags, Link},
    folders::Mailbox,
    imap::{self, positive},
};
use crate::sqlite::Value::{Bytes, Int, Text};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{BufReader, Read, Write},
};

mod move_messages;

const BATCH: usize = 128;
const INCOMPLETE: &str = "El servidor no confirmó los UID solicitados";
const CHANGED: &str = "Los mensajes locales han cambiado. Vuelve a sincronizar la carpeta";
const RECOVERY: &str = "Recuperados de IMAP";

#[derive(Default, Debug, Eq, PartialEq)]
pub struct Changes {
    pub pulled: usize,
    pub pushed: usize,
    pub recovered: usize,
    pub conflicts: usize,
}

impl fmt::Display for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Marcas IMAP · {} en este equipo · {} en el servidor",
            self.pulled, self.pushed
        )?;
        if self.recovered > 0 {
            write!(f, " · {} en «{RECOVERY}»", self.recovered)?;
        }
        if self.conflicts == 1 {
            f.write_str(" · 1 mensaje sin conciliar")?;
        } else if self.conflicts > 1 {
            write!(f, " · {} mensajes sin conciliar", self.conflicts)?;
        }
        Ok(())
    }
}

impl Account {
    /// One TLS handshake and authentication for a two-way folder check.
    pub fn sync_two_way(
        &self,
        db: &Store,
        local_key: &str,
        older: bool,
    ) -> Result<(super::Report, Changes)> {
        let wire = resolve(db, self, local_key)?;
        let folder = mailbox(&wire, local_key)?;
        download_and_reconcile(&mut self.connect_imap()?, self, db, folder, older)
    }
    /// Explicit marks-only check.
    pub fn reconcile_imap(&self, db: &Store, local_key: &str) -> Result<Changes> {
        let wire = resolve(db, self, local_key)?;
        let folder = mailbox(&wire, local_key)?;
        reconcile(&mut self.connect_imap()?, self, db, folder)
    }
}

fn download_and_reconcile(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    folder: Mailbox,
    older: bool,
) -> Result<(super::Report, Changes)> {
    imap::authenticate(io, account)?;
    let (report, validity) = imap::download(io, account, db, older, &folder)?;
    let changes = reconcile_authenticated(io, account, db, folder, Some(validity))?;
    Ok((report, changes))
}

fn resolve(db: &Store, account: &Account, key: &str) -> Result<String> {
    if key == "inbox" {
        return Ok("INBOX".to_string());
    }
    db.wire_name(&account.imap, key)?
        .ok_or_else(|| "Elige una carpeta del servidor IMAP de esta cuenta".into())
}

fn mailbox<'a>(wire: &'a str, local: &'a str) -> Result<Mailbox<'a>> {
    if wire == "INBOX" && local == "inbox" {
        Ok(Mailbox::INBOX)
    } else {
        Mailbox::remote(wire, local)
    }
}

fn uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

struct Session<'a, T> {
    io: &'a mut BufReader<T>,
    tag: usize,
    validity: u32,
}

impl<T: Read + Write> Session<'_, T> {
    fn request(&mut self, cmd: &str) -> Result<Vec<String>> {
        self.tag += 1;
        let reply = imap::imap(self.io, self.tag, cmd)?;
        imap::check_validity(&reply, self.validity)?;
        Ok(reply)
    }

    fn fetch(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Flags>> {
        let rows = self.request(&format!("UID FETCH {} (UID FLAGS)", uid_set(uids)))?;
        let mut found = BTreeMap::new();
        for row in rows {
            if let Some((uid, flags)) = Flags::from_fetch(&row)?
                && uids.binary_search(&uid).is_ok()
                && found.insert(uid, flags).is_some()
            {
                return Err("El servidor devolvió marcas ambiguas para un UID".into());
            }
        }
        Ok(found)
    }

    fn publish(
        &mut self,
        pending: &mut Vec<Update<'_>>,
        changes: &mut Changes,
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        let pushed = pending
            .iter()
            .filter(|p| p.push())
            .map(|p| p.entry.uid)
            .collect::<Vec<_>>();
        if pushed.is_empty() {
            return Ok(());
        }
        for (name, read) in [("\\Seen", true), ("\\Flagged", false)] {
            let flag = |f: Flags| if read { f.read } else { f.starred };
            for (want, op) in [(true, "+"), (false, "-")] {
                let uids = pending
                    .iter()
                    .filter(|p| flag(p.remote) != want && flag(p.next_remote) == want)
                    .map(|p| p.entry.uid)
                    .collect::<Vec<_>>();
                if !uids.is_empty() {
                    check()?;
                    self.request(&format!(
                        "UID STORE {} {op}FLAGS.SILENT ({name})",
                        uid_set(&uids)
                    ))?;
                }
            }
        }
        let verified = self.fetch(&pushed)?;
        pending.retain(|p| {
            let confirmed = !p.push() || verified.get(&p.entry.uid) == Some(&p.next_remote);
            if !confirmed {
                changes.conflicts += 1;
            }
            confirmed
        });
        Ok(())
    }

    fn search(&mut self, uids: &[u32]) -> Result<BTreeSet<u32>> {
        let rows = self.request(&format!("UID SEARCH UID {}", uid_set(uids)))?;
        let mut found = BTreeSet::new();
        for uid in imap::search_results(&rows, self.tag, uids.len())? {
            if uids.binary_search(&uid).is_err() || !found.insert(uid) {
                return Err(INCOMPLETE.into());
            }
        }
        Ok(found)
    }
}

// Keep each original MIME source and all of its tags and attachments. A
// distinct hash per retired link allows a later new UID with identical bytes
// to download normally, even after repeated removals of the same content.
fn recover(db: &Store, id: i64) -> Result<()> {
    let folder = db.ensure_folder(RECOVERY)?;
    let hash = blake3::derive_key("rustbird retired IMAP link v1", &id.to_be_bytes());
    db.connection().exec(
        "UPDATE mail SET folder=?,previous=NULL,hash=? WHERE id=?",
        &[Text(&folder), Bytes(&hash), Int(id)],
    )?;
    db.connection()
        .exec("DELETE FROM imap_links WHERE id=?", &[Int(id)])?;
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Entry {
    id: i64,
    uid: u32,
    local: Flags,
    baseline: Option<(Flags, Flags)>,
}

struct Folder<'a> {
    db: &'a Store,
    account: &'a Account,
    mailbox: Mailbox<'a>,
    validity: u32,
}

impl Folder<'_> {
    fn records(&self, after: u32) -> Result<Vec<Entry>> {
        self.db.connection().query(
            "SELECT l.id,l.uid,m.seen,m.star,b.id,
                    b.local_seen,b.local_star,b.remote_seen,b.remote_star
             FROM imap_links l JOIN mail m ON m.id=l.id AND m.folder=l.folder
             LEFT JOIN imap_baselines b ON b.id=l.id
             WHERE l.server=? AND l.account=? AND l.mailbox=? AND l.folder=? AND l.validity=?
               AND l.uid>? AND l.uid<=4294967295 ORDER BY l.uid LIMIT ?",
            &[
                Text(imap::server_key(self.account)?),
                Text(&self.account.email),
                Text(self.mailbox.wire),
                Text(self.mailbox.local),
                Int(self.validity.into()),
                Int(after.into()),
                Int(BATCH as i64),
            ],
            |row| {
                let read = |col| Flags {
                    read: row.int(col) != 0,
                    starred: row.int(col + 1) != 0,
                };
                Entry {
                    id: row.int(0),
                    uid: row.int(1) as u32,
                    local: read(2),
                    baseline: (row.int(4) != 0).then(|| (read(5), read(7))),
                }
            },
        )
    }

    fn stale(&self) -> Result<usize> {
        Ok(self.db.connection().query(
            "SELECT count(*) FROM imap_links l JOIN mail m ON m.id=l.id AND m.folder=l.folder
             WHERE l.server=? AND l.account=? AND l.mailbox=? AND l.folder=? AND l.validity!=?",
            &[
                Text(imap::server_key(self.account)?),
                Text(&self.account.email),
                Text(self.mailbox.wire),
                Text(self.mailbox.local),
                Int(self.validity.into()),
            ],
            |r| r.int(0) as usize,
        )?[0])
    }
}

struct Update<'a> {
    entry: &'a Entry,
    remote: Flags,
    next_local: Flags,
    next_remote: Flags,
}

impl Update<'_> {
    fn push(&self) -> bool {
        self.next_remote != self.remote
    }
}

// Compare each flag against its own previous local and server values. Both
// sides can advance independently, including a local star and a remote read.
fn merge(local: bool, remote: bool, old_local: bool, old_remote: bool) -> Option<(bool, bool)> {
    match (local != old_local, remote != old_remote) {
        (true, false) => Some((local, local)),
        (false, true) => Some((remote, remote)),
        (true, true) if local != remote => None,
        _ => Some((local, remote)),
    }
}

fn plan(entry: &Entry, remote: Flags, allowed: Flags) -> Option<Update<'_>> {
    let local = entry.local;
    // A profile from before baselines needs one observation before a delta
    // can be inferred. Never guess which side should overwrite the other.
    let (a, b) = entry.baseline.unwrap_or((local, remote));
    let (read, seen) = merge(local.read, remote.read, a.read, b.read)?;
    let (starred, flagged) = merge(local.starred, remote.starred, a.starred, b.starred)?;
    if (seen != remote.read && !allowed.read) || (flagged != remote.starred && !allowed.starred) {
        return None;
    }
    Some(Update {
        entry,
        remote,
        next_local: Flags { read, starred },
        next_remote: Flags {
            read: seen,
            starred: flagged,
        },
    })
}

fn reconcile(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    mailbox: Mailbox,
) -> Result<Changes> {
    flags::init(db)?;
    imap::authenticate(io, account)?;
    reconcile_authenticated(io, account, db, mailbox, None)
}

fn reconcile_authenticated(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    mailbox: Mailbox,
    expected: Option<u32>,
) -> Result<Changes> {
    let info = imap::imap(io, 2, &mailbox.select(true))?;
    let validity = imap::validity(&info)?.ok_or(flags::STALE)?;
    if expected.is_some_and(|generation| generation != validity) {
        return Err(flags::STALE.into());
    }
    let folder = Folder {
        db,
        account,
        mailbox,
        validity,
    };
    let allowed = flags::permissions(&info)?;
    let mut session = Session {
        io,
        tag: 2,
        validity,
    };
    let mut changes = Changes {
        conflicts: folder.stale()?,
        ..Default::default()
    };
    let mut after = 0;
    loop {
        let entries = folder.records(after)?;
        let Some(last) = entries.last() else { break };
        let ids = entries.iter().map(|e| e.uid).collect::<Vec<_>>();
        let current = session.fetch(&ids)?;
        let mut missing = Vec::new();
        let mut pending = Vec::new();
        for entry in &entries {
            let Some(&remote) = current.get(&entry.uid) else {
                missing.push(entry.uid);
                continue;
            };
            if entry.baseline == Some((entry.local, remote)) {
                continue;
            }
            if entry.baseline.is_none() && entry.local != remote {
                changes.conflicts += 1;
            }
            if let Some(change) = plan(entry, remote, allowed) {
                pending.push(change);
            } else {
                changes.conflicts += 1;
            }
        }
        if !missing.is_empty() && !session.search(&missing)?.is_empty() {
            return Err(INCOMPLETE.into());
        }
        // Avoid holding SQLite's write lock during network I/O. Revalidate
        // before each STORE and under the transaction that updates the cache.
        let check = || -> Result<()> {
            if folder.records(after)? != entries {
                return Err(CHANGED.into());
            }
            Ok(())
        };
        session.publish(&mut pending, &mut changes, &check)?;
        if !pending.is_empty() || !missing.is_empty() {
            db.connection().write(|| {
                check()?;
                for entry in entries
                    .iter()
                    .filter(|e| missing.binary_search(&e.uid).is_ok())
                {
                    recover(db, entry.id)?;
                    changes.recovered += 1;
                }
                for p in pending {
                    if p.entry.local != p.next_local {
                        db.connection().exec(
                            "UPDATE mail SET seen=?,star=? WHERE id=?",
                            &[
                                Int(p.next_local.read.into()),
                                Int(p.next_local.starred.into()),
                                Int(p.entry.id),
                            ],
                        )?;
                        changes.pulled += 1;
                    }
                    if p.push() {
                        changes.pushed += 1;
                    }
                    flags::remember(db, p.entry.id, p.next_remote)?;
                }
                Ok(())
            })?;
        }
        after = last.uid;
        if entries.len() < BATCH {
            break;
        }
    }
    let _ = command(io, "END LOGOUT");
    Ok(changes)
}

#[cfg(test)]
mod tests;

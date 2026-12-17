//! RFC 6851. MOVE is one explicit command. Never emulate it with COPY,
//! \Deleted and EXPUNGE, and never retry it on an uncertain connection.
use super::*;
use crate::transport::folders::quoted_remote;

const UNCERTAIN: &str =
    "Movimiento sin confirmar. Revisa las dos carpetas del servidor antes de repetirlo";
const CACHE_ERROR: &str = "IMAP aceptó el movimiento, pero la copia local no se pudo actualizar. Sincroniza las dos carpetas";

impl Account {
    /// Move a selection from one linked mailbox to another known mailbox.
    pub fn move_imap(&self, db: &Store, ids: &[i64], destination: &str) -> Result<String> {
        let plan = Movement::prepare(db, self, ids, destination)?;
        plan.execute(&mut self.connect_imap()?, db, self)
    }
}

struct Movement<'a> {
    destination: &'a str,
    wire: String,
    quoted: String,
    links: Vec<(Link, blake3::Hash)>,
}

impl<'a> Movement<'a> {
    fn prepare(db: &Store, account: &Account, ids: &[i64], destination: &'a str) -> Result<Self> {
        if ids.is_empty() || ids.len() > BATCH {
            return Err(
                format!("Selecciona de 1 a {BATCH} mensajes de la misma carpeta IMAP").into(),
            );
        }
        let wire = resolve(db, account, destination)?;
        let quoted = if wire == "INBOX" {
            "INBOX".to_string()
        } else {
            quoted_remote(&wire)?
        };
        let mut links = Vec::new();
        for &id in ids {
            let link = Link::load(db, account, id)?;
            if link.wire == wire || link.folder == destination {
                return Err("Elige una carpeta IMAP distinta de la actual".into());
            }
            // A local hash collision must never coalesce two messages or
            // silently attach the UID of an imported copy to an IMAP link.
            let hash = Store::message_hash(&db.raw(id)?, destination);
            if !db
                .connection()
                .query(
                    "SELECT 1 FROM mail WHERE hash=?",
                    &[Bytes(hash.as_bytes())],
                    |_| (),
                )?
                .is_empty()
            {
                return Err("Ya hay una copia idéntica en la carpeta de destino".into());
            }
            links.push((link, hash));
        }
        links.sort_by_key(|(link, _)| link.uid);
        let source = &links[0].0;
        if links.windows(2).any(|pair| pair[0].0.uid == pair[1].0.uid)
            || links.iter().any(|(l, _)| {
                l.wire != source.wire || l.folder != source.folder || l.validity != source.validity
            })
            || resolve(db, account, &source.folder)? != source.wire
        {
            return Err("Elige mensajes distintos de una sola carpeta IMAP".into());
        }
        Ok(Self {
            destination,
            wire,
            quoted,
            links,
        })
    }

    fn check(&self, db: &Store, account: &Account) -> Result<()> {
        if resolve(db, account, self.destination)? != self.wire {
            return Err(CHANGED.into());
        }
        for (link, _) in &self.links {
            link.check_local(db, account)?;
        }
        Ok(())
    }

    fn execute(
        &self,
        io: &mut BufReader<impl Read + Write>,
        db: &Store,
        account: &Account,
    ) -> Result<String> {
        let source = &self.links[0].0;
        let folder = mailbox(&source.wire, &source.folder)?;
        imap::authenticate(io, account)?;
        let caps = imap::capabilities(io, 2)?;
        let offered = |cap| caps.iter().any(|c| c == cap);
        // A server advertising both revisions still uses rev1 until ENABLE.
        let rev2 = offered("IMAP4REV2") && !offered("IMAP4REV1");
        if !offered("MOVE") && !rev2 {
            return Err("El servidor no admite MOVE. No se ha movido ningún mensaje".into());
        }
        let info = imap::imap(io, 3, &folder.select(true))?;
        if imap::validity(&info)? != Some(source.validity) {
            return Err(flags::STALE.into());
        }
        if !imap::writable(&info, 3) {
            return Err("La carpeta de origen es de solo lectura".into());
        }
        let mut session = Session {
            io,
            tag: 3,
            validity: source.validity,
        };
        let uids = self.links.iter().map(|(l, _)| l.uid).collect::<Vec<_>>();
        if session.search(&uids)?.len() != uids.len() {
            return Err(INCOMPLETE.into());
        }
        self.check(db, account)?;
        let cmd = format!("UID MOVE {} {}", uid_set(&uids), self.quoted);
        let reply = session.request(&cmd).map_err(|_| UNCERTAIN)?;
        let mapped = copyuid(&reply, session.tag, &uids);
        // OK can also mean no UIDs matched. With no trustworthy mapping, use
        // SEARCH for independent confirmation and keep an unlinked backup.
        if mapped.is_none() && !session.search(&uids).map_err(|_| UNCERTAIN)?.is_empty() {
            return Err(UNCERTAIN.into());
        }
        let _ = command(io, "END LOGOUT");
        db.connection()
            .write(|| {
                self.check(db, account)?;
                for (link, hash) in &self.links {
                    let Some((validity, mapping)) = &mapped else {
                        recover(db, link.id)?;
                        continue;
                    };
                    db.connection().exec(
                        "UPDATE mail SET folder=?,previous=NULL,hash=? WHERE id=?",
                        &[Text(self.destination), Bytes(hash.as_bytes()), Int(link.id)],
                    )?;
                    db.connection().exec(
                        "UPDATE imap_links SET mailbox=?,folder=?,validity=?,uid=? WHERE id=?",
                        &[
                            Text(&self.wire),
                            Text(self.destination),
                            Int((*validity).into()),
                            Int(mapping[&link.uid].into()),
                            Int(link.id),
                        ],
                    )?;
                }
                Ok(())
            })
            .map_err(|_| CACHE_ERROR)?;
        let count = uids.len();
        if mapped.is_some() {
            Ok(if count == 1 {
                "Mensaje movido en IMAP y en la copia local".into()
            } else {
                format!("{count} mensajes movidos en IMAP y en la copia local")
            })
        } else {
            Ok(format!(
                "IMAP aceptó el movimiento sin confirmar los nuevos UID. Sincroniza el destino. Copias en «{RECOVERY}» · {count}"
            ))
        }
    }
}

fn copyuid(rows: &[String], tag: usize, uids: &[u32]) -> Option<(u32, BTreeMap<u32, u32>)> {
    let tagged = format!("R{tag} OK [COPYUID ");
    let mut codes = rows.iter().filter_map(|s| {
        s.strip_prefix("* OK [COPYUID ")
            .or_else(|| s.strip_prefix(&tagged))
    });
    let (fields, _) = codes.next()?.split_once(']')?;
    if codes.next().is_some() {
        return None;
    }
    let mut fields = fields.split_ascii_whitespace();
    let validity = positive(fields.next()?)?;
    let old = imap::expand(fields.next()?, uids.len())?;
    let new = imap::expand(fields.next()?, uids.len())?;
    let mut source = old.clone();
    source.sort_unstable();
    if fields.next().is_some()
        || source != uids
        || new.iter().collect::<BTreeSet<_>>().len() != uids.len()
    {
        return None;
    }
    Some((validity, old.into_iter().zip(new).collect()))
}

#[cfg(test)]
#[path = "move_tests.rs"]
mod tests;

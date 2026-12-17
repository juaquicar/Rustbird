//! IMAP LIST names are protocol identifiers. Keep them byte-for-byte, and
//! decode modified UTF-7 only for the path presented to the user.
use super::{Account, Result, Store, command, flags, imap, line};
use crate::sqlite::Value::{Int, Text};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use std::{
    collections::HashSet,
    io::{BufReader, Read, Write},
};

const MAX_NAME: usize = 4096;
const INVALID: &str = "Nombre de carpeta IMAP incorrecto";

pub(super) struct Mailbox<'a> {
    pub(super) wire: &'a str,
    pub(super) local: &'a str,
}

impl<'a> Mailbox<'a> {
    pub(super) const INBOX: Self = Self {
        wire: "INBOX",
        local: "inbox",
    };

    pub(super) fn remote(wire: &'a str, local: &'a str) -> Result<Self> {
        if !remote_name(wire) || local.is_empty() || local == "inbox" {
            return Err(INVALID.into());
        }
        Ok(Self { wire, local })
    }

    pub(super) fn select(&self, writable: bool) -> String {
        let method = if writable { "SELECT" } else { "EXAMINE" };
        if self.wire == "INBOX" {
            return format!("{method} INBOX");
        }
        format!("{method} {}", quote(self.wire))
    }

    pub(super) fn cursor(&self, prefix: String) -> String {
        if self.wire == "INBOX" {
            prefix
        } else {
            // Different mailboxes may share a UIDVALIDITY. Include both ends
            // of the mapping, so a new local copy can be populated from scratch.
            format!(
                "{prefix}/{}/{}",
                URL_SAFE_NO_PAD.encode(self.wire),
                URL_SAFE_NO_PAD.encode(self.local)
            )
        }
    }
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && !name.chars().any(char::is_control)
}

fn remote_name(name: &str) -> bool {
    valid(name) && !name.eq_ignore_ascii_case("INBOX")
}

fn quote(name: &str) -> String {
    let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

pub(super) fn quoted_remote(name: &str) -> Result<String> {
    if !remote_name(name) {
        return Err(INVALID.into());
    }
    Ok(quote(name))
}

fn decode(name: &str) -> Option<String> {
    let mut remaining = name;
    let mut result = String::new();
    while let Some((text, encoded)) = remaining.split_once('&') {
        result.push_str(text);
        let (part, rest) = encoded.split_once('-')?;
        remaining = rest;
        if part.is_empty() {
            result.push('&');
            continue;
        }
        let bytes = STANDARD_NO_PAD.decode(part.replace(',', "/")).ok()?;
        let (units, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        for ch in char::decode_utf16(units.iter().copied().map(u16::from_be_bytes)) {
            let ch = ch.ok()?;
            if ch.is_control() {
                return None;
            }
            result.push(ch);
        }
    }
    result.push_str(remaining);
    Some(result)
}

fn quoted(input: &str) -> Result<(String, &str)> {
    let mut chars = input.strip_prefix('"').ok_or(INVALID)?.chars();
    let mut value = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok((value, chars.as_str())),
            '\\' => value.push(
                chars
                    .next()
                    .filter(|ch| matches!(ch, '\\' | '"'))
                    .ok_or(INVALID)?,
            ),
            _ => value.push(ch),
        }
    }
    Err(INVALID.into())
}

// Always consume literals, even when a parent is marked \Noselect.
fn name(io: &mut BufReader<impl Read>, input: &str) -> Result<String> {
    if input.starts_with('"') {
        return Ok(quoted(input)?.0);
    }
    if let Some(size) = input.strip_prefix('{') {
        let size = size.strip_suffix('}').ok_or(INVALID)?;
        let len = size.strip_suffix('+').unwrap_or(size).parse::<usize>()?;
        if len > MAX_NAME {
            return Err(INVALID.into());
        }
        let mut bytes = vec![0; len];
        io.read_exact(&mut bytes)?;
        if !line(io, 8192)?.is_empty() {
            return Err(INVALID.into());
        }
        return Ok(String::from_utf8(bytes)?);
    }
    Ok(input
        .split_ascii_whitespace()
        .next()
        .ok_or(INVALID)?
        .to_owned())
}

pub(super) fn list(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
) -> Result<Vec<(String, String)>> {
    imap::authenticate(io, account)?;
    let rows = discover(io, 2)?;
    let _ = command(io, "END LOGOUT");
    let mut seen = HashSet::new();
    Ok(rows
        .into_iter()
        .filter(|item| item.selectable && seen.insert(item.wire.clone()))
        .map(Listing::names)
        .collect())
}

struct Listing {
    wire: String,
    separator: Option<char>,
    selectable: bool,
    children: bool,
    allows_children: bool,
}

impl Listing {
    fn names(self) -> (String, String) {
        let decoded = decode(&self.wire).unwrap_or_else(|| self.wire.clone());
        let path = match self.separator {
            Some(ch) => decoded.replace(ch, " / "),
            None => decoded,
        };
        (self.wire, path)
    }
}

fn discover(io: &mut BufReader<impl Read + Write>, tag: usize) -> Result<Vec<Listing>> {
    command(io, &format!("R{tag} LIST \"\" \"*\""))?;
    let mut folders = Vec::new();
    let mut total = 0;
    for _ in 0..8192 {
        let row = line(io, 8192)?;
        let upper = row.to_ascii_uppercase();
        if imap::done(&upper, tag)? {
            return Ok(folders);
        }
        total += row.len();
        if total > 4_000_000 {
            break;
        }
        if !upper.starts_with("* LIST (") {
            continue;
        }
        let (flags, rest) = row["* LIST (".len()..].split_once(')').ok_or(INVALID)?;
        let rest = rest.trim_start();
        let (separator, input) = if rest.starts_with('"') {
            let (delimiter, input) = quoted(rest)?;
            let delimiter = delimiter.parse::<char>().map_err(|_| INVALID)?;
            if delimiter.is_control() {
                return Err(INVALID.into());
            }
            (Some(delimiter), input)
        } else {
            let (nil, input) = rest.split_once(' ').ok_or(INVALID)?;
            if !nil.eq_ignore_ascii_case("NIL") {
                return Err(INVALID.into());
            }
            (None, input)
        };
        let mut wire = name(io, input.trim_start())?;
        total += wire.len();
        if !valid(&wire) {
            continue;
        }
        if wire.eq_ignore_ascii_case("INBOX") {
            wire = "INBOX".to_owned();
        }
        let has = |flag| {
            flags
                .split_ascii_whitespace()
                .any(|f| f.eq_ignore_ascii_case(flag))
        };
        folders.push(Listing {
            wire,
            separator,
            selectable: !has("\\Noselect") && !has("\\NonExistent"),
            children: has("\\HasChildren"),
            allows_children: !has("\\Noinferiors") && !has("\\NonExistent"),
        });
    }
    Err("Demasiadas carpetas IMAP".into())
}

// RFC 3501 modified UTF-7 uses one shift per run of non-ASCII characters,
// big-endian UTF-16 code units, no padding, and ',' in place of '/'.
fn encode(name: &str) -> Result<String> {
    if !remote_name(name)
        || name.trim().is_empty()
        || name.trim() != name
        || name.contains('/')
        || matches!(name, "." | "..")
    {
        return Err("Escribe un nombre de carpeta IMAP válido".into());
    }
    let mut wire = String::new();
    let mut bytes = Vec::new();
    let flush = |wire: &mut String, bytes: &mut Vec<u8>| {
        if !bytes.is_empty() {
            wire.push('&');
            wire.push_str(&STANDARD_NO_PAD.encode(&*bytes).replace('/', ","));
            wire.push('-');
            bytes.clear();
        }
    };
    for ch in name.chars() {
        if ch.is_ascii() {
            flush(&mut wire, &mut bytes);
            wire.push(ch);
            if ch == '&' {
                wire.push('-');
            }
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                bytes.extend(unit.to_be_bytes());
            }
        }
    }
    flush(&mut wire, &mut bytes);
    if wire.len() > MAX_NAME || name.len() > 4000 {
        return Err(INVALID.into());
    }
    Ok(wire)
}

fn encode_path(name: &str) -> Result<String> {
    if name.len() > 4000 {
        return Err(INVALID.into());
    }
    let mut parts = name.split('/').peekable();
    let mut path = String::new();
    while let Some(part) = parts.next() {
        if path.is_empty() && parts.peek().is_some() && part.eq_ignore_ascii_case("INBOX") {
            path.push_str("INBOX");
        } else {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(&encode(part)?);
        }
    }
    Ok(path)
}

// The UI uses slash-separated paths. LIST identifies the existing parent
// and its actual hierarchy delimiter, which can differ between namespaces.
fn create_target(path: &str, rows: &[Listing]) -> Result<String> {
    let wire = if let Some((parent, leaf)) = path.rsplit_once('/') {
        let mut parents = rows.iter().filter_map(|row| {
            let sep = row.separator?;
            (row.allows_children && row.wire.split(sep).eq(parent.split('/')))
                .then_some((&row.wire, sep))
        });
        let (prefix, sep) = parents
            .next()
            .ok_or("Elige una carpeta superior existente que admita subcarpetas")?;
        if parents.next().is_some() || leaf.contains(sep) {
            return Err(INVALID.into());
        }
        format!("{prefix}{sep}{leaf}")
    } else {
        if rows
            .iter()
            .any(|r| r.separator.is_some_and(|sep| path.contains(sep)))
        {
            return Err(INVALID.into());
        }
        path.to_owned()
    };
    if rows.iter().any(|r| r.wire == wire) {
        return Err("Ya hay una carpeta con este nombre en el servidor".into());
    }
    Ok(wire)
}

impl Account {
    pub fn create_imap_folder(&self, db: &Store, name: &str) -> Result<String> {
        let wire = encode_path(name)?;
        create(&mut self.connect_imap()?, self, db, &wire)
    }

    pub fn rename_imap_folder(&self, db: &Store, local_key: &str, name: &str) -> Result<String> {
        let wire = encode(name)?;
        let old = db.wire_name(&self.imap, local_key)?.ok_or(INVALID)?;
        let folder = Mailbox::remote(&old, local_key)?;
        if wire == old {
            return Err("Escribe un nombre de carpeta diferente".into());
        }
        rename(&mut self.connect_imap()?, self, db, folder, &wire)
    }
}

fn create(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    wire: &str,
) -> Result<String> {
    imap::authenticate(io, account)?;
    let rows = discover(io, 2)?;
    let wire = create_target(wire, &rows)?;
    imap::imap(io, 3, &format!("CREATE {}", quoted_remote(&wire)?))
        .map_err(|_| "Creación sin confirmar. Consulta la lista de carpetas antes de repetirla")?;
    let warning = "Carpeta creada. Vuelve a buscar carpetas IMAP para añadirla al perfil";
    let created = discover(io, 4)
        .map_err(|_| warning)?
        .into_iter()
        .find(|r| r.selectable && r.wire == wire)
        .ok_or(warning)?;
    let _ = command(io, "END LOGOUT");
    if db
        .map_folders(&account.imap, &[created.names()])
        .map_err(|_| warning)?
        != 1
    {
        return Err(warning.into());
    }
    Ok("Carpeta creada en IMAP y añadida al perfil".into())
}

fn rename(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    old: Mailbox,
    leaf: &str,
) -> Result<String> {
    flags::init(db)?;
    let conn = db.connection();
    imap::authenticate(io, account)?;
    let rows = discover(io, 2)?;
    let current = rows
        .iter()
        .find(|r| r.wire == old.wire && r.selectable)
        .ok_or(INVALID)?;
    // RENAME also renames descendants. Only change the final component of
    // a leaf mailbox, never its parent or an unconfirmed subtree.
    let mut target = leaf.to_owned();
    if let Some(sep) = current.separator {
        let prefix = format!("{}{sep}", old.wire);
        if leaf.contains(sep) || rows.iter().any(|r| r.wire.starts_with(&prefix)) {
            return Err("Elige una carpeta sin subcarpetas y escribe solo el nombre nuevo".into());
        }
        if let Some((parent, _)) = old.wire.rsplit_once(sep) {
            target = format!("{parent}{sep}{leaf}");
        }
    }
    let wire = target.as_str();
    if current.children || rows.iter().any(|r| r.wire == wire) {
        return Err("Elige una carpeta sin subcarpetas y un nombre libre".into());
    }
    let mut display = decode(wire).ok_or(INVALID)?;
    if let Some(sep) = current.separator {
        display = display.replace(sep, "/");
    }
    if display.len() > 4000 {
        return Err(INVALID.into());
    }
    let title = format!("IMAP/{display}");
    let server = imap::server_key(account)?;
    if !conn
        .query(
            "SELECT 1 FROM imap_folders WHERE server=? AND wire=?
             UNION ALL SELECT 1 FROM local_folders WHERE name=? AND key!=?",
            &[
                Text(&account.imap),
                Text(wire),
                Text(&title),
                Text(old.local),
            ],
            |_| (),
        )?
        .is_empty()
    {
        return Err("Ya hay una carpeta con este nombre en el perfil".into());
    }
    let info = imap::imap(io, 3, &old.select(false))?;
    let validity = imap::validity(&info)?.ok_or(flags::STALE)?;
    if !conn
        .query(
            "SELECT 1 FROM imap_links WHERE server=? AND account=? AND folder=?
             AND mailbox=? AND validity!=? LIMIT 1",
            &[
                Text(server),
                Text(&account.email),
                Text(old.local),
                Text(old.wire),
                Int(validity.into()),
            ],
            |_| (),
        )?
        .is_empty()
    {
        return Err(flags::STALE.into());
    }
    let target = Mailbox::remote(wire, old.local)?;
    let old_key = imap::cursor_key(account, validity, &old)?;
    let new_key = imap::cursor_key(account, validity, &target)?;
    let cmd = format!(
        "RENAME {} {}",
        quoted_remote(old.wire)?,
        quoted_remote(wire)?
    );
    let uncertain =
        "Cambio de nombre sin confirmar. Comprueba las carpetas del servidor antes de repetirlo";
    imap::imap(io, 4, &cmd).map_err(|_| uncertain)?;
    let _ = command(io, "END LOGOUT");
    let cache_error = "Nombre cambiado en el servidor. No se pudo actualizar la carpeta local. Vuelve a buscar carpetas IMAP";
    conn.write(|| {
        let changed = conn.exec(
            "UPDATE imap_folders SET wire=? WHERE key=? AND server=? AND wire=?",
            &[
                Text(wire),
                Text(old.local),
                Text(&account.imap),
                Text(old.wire),
            ],
        )?;
        if changed != 1 {
            return Err(INVALID.into());
        }
        conn.exec(
            "UPDATE local_folders SET name=? WHERE key=?",
            &[Text(&title), Text(old.local)],
        )?;
        conn.exec(
            "UPDATE imap_links SET mailbox=?
             WHERE server=? AND account=? AND folder=? AND mailbox=?",
            &[
                Text(wire),
                Text(server),
                Text(&account.email),
                Text(old.local),
                Text(old.wire),
            ],
        )?;
        conn.exec(
            "UPDATE settings SET key=? WHERE key=?",
            &[Text(&new_key), Text(&old_key)],
        )?;
        Ok(())
    })
    .map_err(|_| cache_error)?;
    Ok("Nombre actualizado en la carpeta IMAP y en el perfil".into())
}

#[cfg(test)]
#[path = "folder_tests.rs"]
mod tests;

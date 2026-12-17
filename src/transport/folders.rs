//! IMAP LIST names are protocol identifiers. Keep them byte-for-byte, and
//! decode modified UTF-7 only for the path presented to the user.
use super::{Account, Result, command, imap, line};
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
    command(io, "R2 LIST \"\" \"*\"")?;
    let mut folders = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    for _ in 0..8192 {
        let row = line(io, 8192)?;
        let upper = row.to_ascii_uppercase();
        if imap::done(&upper, 2)? {
            let _ = command(io, "END LOGOUT");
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
        if !valid(&wire)
            || flags.split_ascii_whitespace().any(|f| {
                f.eq_ignore_ascii_case("\\Noselect") || f.eq_ignore_ascii_case("\\NonExistent")
            })
        {
            continue;
        }
        if wire.eq_ignore_ascii_case("INBOX") {
            wire = "INBOX".to_owned();
        }
        if !seen.insert(wire.clone()) {
            continue;
        }
        let decoded = decode(&wire).unwrap_or_else(|| wire.clone());
        let path = match separator {
            Some(ch) => decoded.replace(ch, " / "),
            None => decoded,
        };
        folders.push((wire, path));
    }
    Err("Demasiadas carpetas IMAP".into())
}

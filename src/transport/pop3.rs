//! POP3 retrieval only. Message numbers change between sessions, so UIDL
//! (stable identifiers) is required and no DELE command is ever issued.
use super::{Account, Report, Result, Store, TOKEN_REJECTED, command, line, receive};
use crate::{MAX_MESSAGE, sqlite::Value::Text};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
};

fn success(reply: &str) -> bool {
    reply == "+OK" || reply.starts_with("+OK ")
}

fn status(io: &mut impl BufRead) -> Result<String> {
    let reply = line(io, 4096)?;
    if success(&reply) {
        Ok(reply)
    } else {
        Err("El servidor POP3 rechazó la operación".into())
    }
}

fn pop(io: &mut BufReader<impl Read + Write>, cmd: &str) -> Result<String> {
    command(io, cmd)?;
    status(io)
}

pub(super) fn greeting(io: &mut impl BufRead) -> Result<()> {
    status(io)?;
    Ok(())
}

fn capabilities(io: &mut BufReader<impl Read + Write>) -> Result<Vec<String>> {
    pop(io, "CAPA")?;
    let mut caps = Vec::new();
    for _ in 0..128 {
        let capability = line(io, 4096)?;
        if capability == "." {
            return Ok(caps);
        }
        caps.push(capability.to_ascii_uppercase());
    }
    Err("Demasiadas funciones POP3".into())
}

pub(super) fn starttls(io: &mut BufReader<impl Read + Write>) -> Result<()> {
    if !capabilities(io)?.iter().any(|s| s == "STLS") {
        return Err("POP3 no ofrece STLS. Se canceló la conexión sin enviar credenciales".into());
    }
    pop(io, "STLS").map_err(|_| "El servidor POP3 no aceptó STLS")?;
    Ok(())
}

fn authenticate(io: &mut BufReader<impl Read + Write>, account: &Account) -> Result<()> {
    if !account.oauth {
        let rejected = "POP3 rechazó la autenticación. Revisa la cuenta y la contraseña de sesión";
        for request in [
            format!("USER {}", account.email),
            format!("PASS {}", account.password),
        ] {
            command(io, &request)?;
            let reply = line(io, 4096)?;
            if reply.starts_with("-ERR [SYS/TEMP]") {
                return Err("El servidor POP3 no está disponible temporalmente".into());
            }
            if reply.starts_with("-ERR") {
                return Err(super::AuthenticationRejected(rejected).into());
            }
            if !success(&reply) {
                return Err("Respuesta inesperada del servidor POP3".into());
            }
        }
        return Ok(());
    }
    if !capabilities(io)?
        .iter()
        .filter_map(|s| s.strip_prefix("SASL "))
        .flat_map(str::split_ascii_whitespace)
        .any(|s| s == "XOAUTH2")
    {
        return Err(super::AuthenticationRejected("El servidor POP3 no ofrece XOAUTH2").into());
    }
    command(io, "AUTH XOAUTH2")?;
    if line(io, 4096)?.trim_end() != "+" {
        return Err(super::AuthenticationRejected(TOKEN_REJECTED).into());
    }
    command(io, &account.sasl_response())?;
    let result = line(io, 4096)?;
    if success(&result) {
        return Ok(());
    }
    if result.starts_with('+') {
        command(io, "")?;
    }
    Err(super::AuthenticationRejected(TOKEN_REJECTED).into())
}

fn listing(io: &mut BufReader<impl Read + Write>) -> Result<Vec<(u32, String)>> {
    pop(io, "UIDL").map_err(|_| "La sincronización POP3 requiere UIDL")?;
    let mut rows = Vec::new();
    for _ in 0..=500_000 {
        let row = line(io, 512)?;
        if row == "." {
            rows.sort_unstable_by_key(|(num, _)| *num);
            if rows.windows(2).any(|p| p[0].0 == p[1].0) {
                return Err("Números de mensaje POP3 duplicados".into());
            }
            return Ok(rows);
        }
        let (num, uid) = row.split_once(' ').ok_or("Respuesta UIDL incorrecta")?;
        let num = num.parse::<u32>()?;
        if num == 0 || !(1..=70).contains(&uid.len()) || !uid.bytes().all(|c| c.is_ascii_graphic())
        {
            return Err("Identificador POP3 incorrecto".into());
        }
        rows.push((num, uid.to_owned()));
    }
    Err("Demasiados identificadores POP3".into())
}

fn retrieve(io: &mut BufReader<impl Read + Write>, num: u32) -> Result<Option<Vec<u8>>> {
    let size = pop(io, &format!("LIST {num}"))?;
    let mut fields = size.split_ascii_whitespace().skip(1);
    if fields.next().and_then(|n| n.parse().ok()) != Some(num) {
        return Err("Número de mensaje POP3 inesperado".into());
    }
    let size = fields
        .next()
        .ok_or("Falta el tamaño del mensaje POP3")?
        .parse::<u64>()?;
    if size > MAX_MESSAGE as u64 {
        return Ok(None);
    }
    pop(io, &format!("RETR {num}"))?;
    let mut raw = Vec::with_capacity(size as usize);
    let mut row = Vec::new();
    loop {
        row.clear();
        io.by_ref()
            .take((MAX_MESSAGE - raw.len() + 3) as u64)
            .read_until(b'\n', &mut row)?;
        if row == b".\r\n" {
            return Ok(Some(raw));
        }
        if !row.ends_with(b"\r\n") || (row.starts_with(b".") && !row.starts_with(b"..")) {
            return Err("Descarga POP3 incompleta o excesiva".into());
        }
        let data = row.strip_prefix(b".").unwrap_or(&row);
        if raw.len() + data.len() > MAX_MESSAGE {
            return Err("El servidor POP3 excedió el tamaño anunciado".into());
        }
        raw.extend_from_slice(data);
    }
}

pub(super) fn sync(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    older: bool,
) -> Result<Report> {
    authenticate(io, account)?;
    let rows = listing(io)?;
    let scope = format!("{}/{}", account.imap, account.email);
    let sql = db.connection();
    sql.exec("CREATE TABLE IF NOT EXISTS pop_seen (account TEXT, uid TEXT, PRIMARY KEY(account,uid)) WITHOUT ROWID", &[])?;
    let known: HashSet<_> = sql
        .query(
            "SELECT uid FROM pop_seen WHERE account=?",
            &[Text(&scope)],
            |row| row.text(0),
        )?
        .into_iter()
        .collect();
    let first = rows.iter().position(|(_, uid)| known.contains(uid));
    let mut pending: Vec<_> = match first {
        None => rows.iter().rev().take(50).collect(),
        Some(i) if older => rows[..i].iter().rev().take(50).collect(),
        Some(i) => rows[i..]
            .iter()
            .filter(|(_, uid)| !known.contains(uid))
            .take(50)
            .collect(),
    };
    if first.is_none() {
        pending.reverse();
    }
    let mut report = Report::default();
    for (num, uid) in pending {
        if let Some(raw) = retrieve(io, *num)? {
            receive(db, &mut report, &raw, false, false, "inbox", |_| Ok(()))?;
        } else {
            report.skipped += 1;
        }
        sql.exec(
            "INSERT OR IGNORE INTO pop_seen(account,uid) VALUES(?,?)",
            &[Text(&scope), Text(uid)],
        )?;
    }
    let _ = command(io, "QUIT");
    Ok(report)
}

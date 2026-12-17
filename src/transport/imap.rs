use super::{
    Account, Report, Result, Store, TOKEN_REJECTED, command,
    flags::{self, Flags},
    folders::Mailbox,
    line, parse_server, receive,
};
use crate::{MAX_MESSAGE, mail::Outgoing};
use std::io::{BufRead, BufReader, Read, Write};

const MAX_LINE: u64 = 2_000_000;
const PAGE: u32 = 50;

pub(super) fn greeting(io: &mut impl BufRead) -> Result<()> {
    let banner = line(io, MAX_LINE)?.to_ascii_uppercase();
    if banner == "* OK" || banner.starts_with("* OK ") {
        Ok(())
    } else {
        Err("Saludo IMAP inesperado".into())
    }
}

pub(super) fn done(s: &str, tag: usize) -> Result<bool> {
    if s == "* BYE" || s.starts_with("* BYE ") {
        return Err("El servidor IMAP cerró la sesión".into());
    }
    if let Some(status) = s.strip_prefix(&format!("R{tag} ")) {
        if status.split_ascii_whitespace().next() != Some("OK") {
            return Err(format!("IMAP rechazó la operación R{tag}").into());
        }
        return Ok(true);
    }
    if !s.starts_with("* ") {
        return Err("Respuesta IMAP inesperada".into());
    }
    Ok(false)
}

fn response(io: &mut impl BufRead, tag: usize) -> Result<Vec<String>> {
    let mut reply = Vec::new();
    let mut size = 0;
    loop {
        let s = line(io, MAX_LINE)?.to_ascii_uppercase();
        if done(&s, tag)? {
            reply.push(s);
            return Ok(reply);
        }
        size += s.len();
        if size > 4_000_000 || reply.len() >= 1024 {
            return Err("Demasiados resultados IMAP".into());
        }
        reply.push(s);
    }
}

pub(super) fn imap(
    io: &mut BufReader<impl Read + Write>,
    tag: usize,
    cmd: &str,
) -> Result<Vec<String>> {
    command(io, &format!("R{tag} {cmd}"))?;
    response(io, tag)
}

fn capabilities(io: &mut BufReader<impl Read + Write>, tag: usize) -> Result<Vec<String>> {
    let response = imap(io, tag, "CAPABILITY")?;
    let caps = response
        .iter()
        .find_map(|s| s.strip_prefix("* CAPABILITY "))
        .ok_or("El servidor IMAP no informó de sus funciones")?;
    Ok(caps.split_ascii_whitespace().map(str::to_owned).collect())
}

pub(super) fn starttls(io: &mut BufReader<impl Read + Write>) -> Result<()> {
    if !capabilities(io, 0)?.iter().any(|s| s == "STARTTLS") {
        return Err(
            "IMAP no ofrece STARTTLS. Se canceló la conexión sin enviar credenciales".into(),
        );
    }
    imap(io, 1, "STARTTLS").map_err(|_| "El servidor IMAP no aceptó STARTTLS")?;
    Ok(())
}

pub(super) fn authenticate(io: &mut BufReader<impl Read + Write>, account: &Account) -> Result<()> {
    let caps = capabilities(io, 0)?;
    let offers = |name| caps.iter().any(|s| s == name);
    let (mechanism, rejected) = if account.oauth {
        if !offers("AUTH=XOAUTH2") {
            return Err("El servidor IMAP no ofrece XOAUTH2".into());
        }
        ("XOAUTH2", TOKEN_REJECTED)
    } else {
        (
            "PLAIN",
            "IMAP rechazó la autenticación. Revisa la cuenta y la contraseña de sesión",
        )
    };
    if account.oauth || offers("AUTH=PLAIN") {
        let token = account.sasl_response();
        if offers("SASL-IR") {
            command(io, &format!("R1 AUTHENTICATE {mechanism} {token}"))?;
        } else {
            command(io, &format!("R1 AUTHENTICATE {mechanism}"))?;
            if line(io, MAX_LINE)?.trim_end() != "+" {
                return Err(rejected.into());
            }
            command(io, &token)?;
        }
    } else {
        if offers("LOGINDISABLED") {
            return Err("El servidor IMAP requiere otro método de autenticación".into());
        }
        let password = account.password.replace('\\', "\\\\").replace('"', "\\\"");
        command(
            io,
            &format!("R1 LOGIN \"{}\" \"{password}\"", account.email),
        )?;
    }
    for _ in 0..128 {
        let row = line(io, 32_768)?.to_ascii_uppercase();
        if account.oauth && row.starts_with('+') {
            // XOAUTH2 can return an encoded error challenge. Complete it
            // with an empty response, without echoing any server-supplied data.
            command(io, "")?;
            return Err(rejected.into());
        }
        if done(&row, 1).map_err(|_| rejected)? {
            return Ok(());
        }
    }
    Err("Demasiadas respuestas de autenticación IMAP".into())
}

pub(super) fn server_key(account: &Account) -> Result<&str> {
    let (host, port) = parse_server(&account.imap, 993)?;
    // Preserve the key used before configurable ports for existing profiles.
    Ok(if port == 993 { host } else { &account.imap })
}

fn cursor_key(account: &Account, validity: u32, mailbox: &Mailbox) -> Result<String> {
    let server = server_key(account)?;
    let prefix = format!("uid/{server}/{}/{validity}", account.email);
    Ok(mailbox.cursor(prefix))
}

pub(super) fn validity(rows: &[String]) -> Result<Option<u32>> {
    let mut found = None;
    for row in rows {
        if let Some(value) = row.strip_prefix("* OK [UIDVALIDITY ") {
            let num = value
                .split_once(']')
                .and_then(|(v, _)| v.parse::<u32>().ok())
                .filter(|&n| n > 0)
                .ok_or("UIDVALIDITY de IMAP incorrecto")?;
            if found.replace(num).is_some_and(|prior| prior != num) {
                return Err("Valores UIDVALIDITY contradictorios".into());
            }
        }
    }
    Ok(found)
}

pub(super) fn check_validity(rows: &[String], expected: u32) -> Result<()> {
    if validity(rows)?.is_some_and(|v| v != expected) {
        return Err("Ha cambiado UIDVALIDITY durante la sesión. Vuelve a sincronizar".into());
    }
    Ok(())
}

fn search(
    io: &mut BufReader<impl Read + Write>,
    info: &[String],
    low: u32,
    high: u32,
    older: bool,
    expected: u32,
) -> Result<Vec<u32>> {
    // Limit the first lookup by sequence number, even for sparse UIDs.
    let query = if high == 0 {
        let exists = info.iter().rev().find_map(|s| {
            s.strip_prefix("* ")?
                .strip_suffix(" EXISTS")?
                .parse::<u32>()
                .ok()
        });
        match exists {
            Some(0) => return Ok(Vec::new()),
            Some(n) if n > PAGE => format!("UID SEARCH {}:*", n - PAGE + 1),
            _ => "UID SEARCH ALL".into(),
        }
    } else if older {
        if low <= 1 {
            return Ok(Vec::new());
        }
        format!("UID SEARCH UID 1:{}", low - 1)
    } else {
        format!("UID SEARCH UID {}:*", high.saturating_add(1))
    };
    let response = imap(io, 3, &query)?;
    check_validity(&response, expected)?;
    let mut uids = Vec::new();
    for row in response.iter().filter_map(|s| s.strip_prefix("* SEARCH ")) {
        for value in row.split_ascii_whitespace() {
            let uid = value
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("UID de búsqueda IMAP incorrecto")?;
            // A reversed UID n:* range can include the last message again.
            if high == 0 || if older { uid < low } else { uid > high } {
                uids.push(uid);
            }
        }
    }
    uids.sort_unstable();
    uids.dedup();
    if high == 0 || older {
        uids.reverse();
    }
    uids.truncate(PAGE as usize);
    if high == 0 {
        uids.reverse();
    }
    Ok(uids)
}

struct Message {
    bytes: Vec<u8>,
    flags: Flags,
}

fn fetch(
    io: &mut BufReader<impl Read + Write>,
    tag: usize,
    uid: u32,
    expected: u32,
) -> Result<Option<Message>> {
    let limit = MAX_MESSAGE + 1;
    command(
        io,
        &format!("R{tag} UID FETCH {uid} (UID FLAGS BODY.PEEK[]<0.{limit}>)"),
    )?;
    let mut received = None;
    let mut got_literal = false;
    let mut metadata = 0;
    for _ in 0..1024 {
        let s = line(io, MAX_LINE)?.to_ascii_uppercase();
        check_validity(std::slice::from_ref(&s), expected)?;
        if done(&s, tag)? {
            if !got_literal {
                return Err("Falta el mensaje solicitado. Vuelve a sincronizar la carpeta".into());
            }
            return Ok(received);
        }
        metadata += s.len();
        if metadata > 4_000_000 {
            return Err("Metadatos IMAP excesivos".into());
        }
        let Some((head, len)) = s.strip_suffix('}').and_then(|s| s.rsplit_once('{')) else {
            if s.contains("BODY[]") {
                return Err("Cuerpo IMAP inesperado".into());
            }
            // Unsolicited flag changes belong to other messages.
            continue;
        };
        if got_literal
            || !head.contains(" FETCH (")
            || !(head.ends_with("BODY[] ") || head.ends_with("BODY[]<0> "))
        {
            return Err("Respuesta FETCH inesperada".into());
        }
        got_literal = true;
        let len = len.parse::<usize>()?;
        if len > limit {
            return Err("El servidor excedió el límite de descarga solicitado".into());
        }
        let mut bytes = Vec::new();
        if len > MAX_MESSAGE {
            let count = std::io::copy(&mut io.by_ref().take(len as u64), &mut std::io::sink())?;
            if count != len as u64 {
                return Err("Descarga IMAP incompleta".into());
            }
        } else {
            bytes.resize(len, 0);
            io.read_exact(&mut bytes)?;
        }
        // UID and FLAGS may follow the literal. Inspect only this FETCH.
        let tail = line(io, MAX_LINE)?.to_ascii_uppercase();
        if !tail.ends_with(')') {
            return Err("Descarga IMAP incompleta".into());
        }
        let fields = format!("{head}{tail}");
        let flags = Flags::parse(&fields, uid)?.ok_or("UID o marcas ausentes en la descarga")?;
        if len <= MAX_MESSAGE {
            received = Some(Message { bytes, flags });
        }
    }
    Err("Demasiadas respuestas FETCH".into())
}

pub(super) fn sync(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    older: bool,
    mailbox: Mailbox,
) -> Result<Report> {
    authenticate(io, account)?;
    let info = imap(io, 2, &mailbox.select(false))?;
    let validity = validity(&info)?.ok_or("Falta UIDVALIDITY en IMAP")?;
    let key = cursor_key(account, validity, &mailbox)?;
    let cursor = db.setting(&key)?;
    let (mut low, mut high) = cursor
        .split_once(':')
        .and_then(|(l, h)| Some((l.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .filter(|(l, h)| *l > 0 && l <= h)
        .unwrap_or((0, 0));
    let uids = search(io, &info, low, high, older, validity)?;
    flags::init(db)?;
    let mut report = Report::default();
    for (i, uid) in uids.into_iter().enumerate() {
        match fetch(io, i + 4, uid, validity)? {
            None => report.skipped += 1,
            Some(message) => {
                if receive(
                    db,
                    &mut report,
                    &message.bytes,
                    message.flags.read,
                    message.flags.starred,
                    mailbox.local,
                )? {
                    flags::record(db, account, &mailbox, &message.bytes, validity, uid)?;
                }
            }
        }
        low = if low == 0 { uid } else { low.min(uid) };
        high = high.max(uid);
        db.configure(&[(&key, &format!("{low}:{high}"))])?;
    }
    let _ = command(io, "END LOGOUT");
    Ok(report)
}

enum AppendReply {
    Continue,
    Confirmed,
    Refused,
}

fn append_reply(io: &mut impl BufRead) -> Result<AppendReply> {
    for _ in 0..128 {
        let row = line(io, 32_768)?.to_ascii_uppercase();
        if row == "+" || row.starts_with("+ ") {
            return Ok(AppendReply::Continue);
        }
        if let Some(status) = row.strip_prefix("R3 ") {
            return match status.split_ascii_whitespace().next() {
                Some("OK") => Ok(AppendReply::Confirmed),
                Some("NO" | "BAD") => Ok(AppendReply::Refused),
                _ => Err("Respuesta APPEND incorrecta".into()),
            };
        }
        if !row.starts_with("* ") || row.starts_with("* BYE") {
            return Err("El servidor interrumpió la sesión APPEND".into());
        }
    }
    Err("Demasiadas respuestas APPEND".into())
}

pub(super) fn append(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    quoted_mailbox: &str,
    out: &Outgoing,
) -> Result<()> {
    // The local draft also has a private Bcc header. The server copy contains
    // exactly the public MIME bytes accepted by SMTP, without dot-stuffing.
    let raw = out.wire();
    if raw.is_empty() || raw.len() > MAX_MESSAGE {
        return Err("Tamaño de copia IMAP no admitido".into());
    }
    authenticate(io, account)?;
    let caps = capabilities(io, 2)?;
    if let Some(limit) = caps.iter().find_map(|s| s.strip_prefix("APPENDLIMIT="))
        && raw.len() as u64 > limit.parse::<u64>()?
    {
        return Err(format!("El correo supera el límite IMAP de {limit} bytes").into());
    }
    // A synchronizing literal allows the server to reject a missing folder or
    // insufficient quota before any message data is transmitted.
    command(
        io,
        &format!("R3 APPEND {quoted_mailbox} (\\Seen) {{{}}}", raw.len()),
    )?;
    let refused = "El servidor rechazó la copia. Revisa la carpeta y la cuota de correo";
    if !matches!(append_reply(io)?, AppendReply::Continue) {
        return Err(refused.into());
    }
    let unknown =
        "Copia sin confirmar. Comprueba la carpeta en el servidor antes de repetir la copia";
    let result = io
        .get_mut()
        .write_all(raw)
        .map_err(|_| unknown)
        .and_then(|_| command(io, "").map_err(|_| unknown))
        .and_then(|_| append_reply(io).map_err(|_| unknown))?;
    match result {
        AppendReply::Confirmed => {
            let _ = command(io, "END LOGOUT");
            Ok(())
        }
        AppendReply::Refused => Err(refused.into()),
        AppendReply::Continue => Err(unknown.into()),
    }
}

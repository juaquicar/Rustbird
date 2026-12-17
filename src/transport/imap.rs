use super::{
    Account, AuthenticationRejected, Report, Result, Store, TOKEN_REJECTED, command,
    flags::{self, Flags},
    folders::Mailbox,
    line, parse_server, receive,
};
use crate::{MAX_MESSAGE, mail::Outgoing};
use std::io::{BufRead, BufReader, Read, Write};
mod recovery;
use recovery::Recovery;

const MAX_LINE: u64 = 2_000_000;
const PAGE: u32 = 50;

impl Report {
    /// An IDLE notification can cover multiple pages. Include duplicates
    /// and malformed mail because both advance the UID cursor.
    pub fn full_imap_page(&self) -> bool {
        self.added + self.duplicates + self.skipped >= PAGE as usize
    }
}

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

pub(super) fn capabilities(
    io: &mut BufReader<impl Read + Write>,
    tag: usize,
) -> Result<Vec<String>> {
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
            return Err(AuthenticationRejected("El servidor IMAP no ofrece XOAUTH2").into());
        }
        ("XOAUTH2", TOKEN_REJECTED)
    } else {
        (
            "PLAIN",
            "IMAP rechazó la autenticación. Revisa la cuenta y la contraseña de sesión",
        )
    };
    let check_rejection = |row: &str| -> Result<()> {
        if row.starts_with("R1 NO [UNAVAILABLE]") || row.starts_with("R1 NO [SERVERBUG]") {
            return Err("Servicio de autenticación IMAP no disponible temporalmente".into());
        }
        if matches!(
            row.strip_prefix("R1 ")
                .and_then(|s| s.split_ascii_whitespace().next()),
            Some("NO" | "BAD")
        ) {
            return Err(AuthenticationRejected(rejected).into());
        }
        Ok(())
    };
    if account.oauth || offers("AUTH=PLAIN") {
        let token = account.sasl_response();
        if offers("SASL-IR") {
            command(io, &format!("R1 AUTHENTICATE {mechanism} {token}"))?;
        } else {
            command(io, &format!("R1 AUTHENTICATE {mechanism}"))?;
            let row = line(io, MAX_LINE)?.to_ascii_uppercase();
            check_rejection(&row)?;
            if row.trim_end() != "+" {
                return Err("Respuesta inesperada durante la autenticación IMAP".into());
            }
            command(io, &token)?;
        }
    } else {
        if offers("LOGINDISABLED") {
            return Err(AuthenticationRejected(
                "El servidor IMAP requiere otro método de autenticación",
            )
            .into());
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
            return Err(AuthenticationRejected(rejected).into());
        }
        check_rejection(&row)?;
        if done(&row, 1)? {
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

pub(super) fn cursor_key(account: &Account, validity: u32, mailbox: &Mailbox) -> Result<String> {
    let server = server_key(account)?;
    let prefix = format!("uid/{server}/{}/{validity}", account.email);
    Ok(mailbox.cursor(prefix))
}

pub(super) fn writable(info: &[String], tag: usize) -> bool {
    info.last()
        .is_some_and(|s| s.starts_with(&format!("R{tag} OK [READ-WRITE]")))
}

pub(super) fn validity(rows: &[String]) -> Result<Option<u32>> {
    let mut found = None;
    for row in rows {
        let Some((_, status)) = row.split_once(' ') else {
            continue;
        };
        if status.starts_with("NO [UIDNOTSTICKY]") || status.starts_with("OK [UIDNOTSTICKY]") {
            return Err("La carpeta IMAP no proporciona identificadores persistentes".into());
        }
        if let Some(value) = status.strip_prefix("OK [UIDVALIDITY ") {
            let num = value
                .split_once(']')
                .and_then(|(v, _)| positive(v))
                .ok_or("UIDVALIDITY de IMAP incorrecto")?;
            if found.replace(num).is_some_and(|prior| prior != num) {
                return Err("Valores UIDVALIDITY contradictorios".into());
            }
        }
    }
    Ok(found)
}

pub(super) fn positive(word: &str) -> Option<u32> {
    if !word.bytes().all(|c| c.is_ascii_digit()) || word.starts_with('0') {
        return None;
    }
    word.parse().ok()
}

pub(super) fn check_validity(rows: &[String], expected: u32) -> Result<()> {
    if validity(rows)?.is_some_and(|v| v != expected) {
        return Err("Ha cambiado UIDVALIDITY durante la sesión. Vuelve a sincronizar".into());
    }
    Ok(())
}

// RFC 4315 permits ranges in either direction and requires positional
// correspondence. Bound expansion by the original selection, even for an
// untrusted response such as 1:4294967295.
pub(super) fn expand(set: &str, limit: usize) -> Option<Vec<u32>> {
    let mut ids = Vec::new();
    for token in set.split(',') {
        let (first, last) = token.split_once(':').unwrap_or((token, token));
        let (first, last) = (positive(first)?, positive(last)?);
        if first.abs_diff(last) as usize >= limit.checked_sub(ids.len())? {
            return None;
        }
        ids.extend(first.min(last)..=first.max(last));
    }
    Some(ids)
}

// Accept a single, complete answer. In IMAP4rev2 an ESEARCH result must
// be correlated to this command and identify UIDs, not sequence numbers.
pub(super) fn search_results(rows: &[String], tag: usize, limit: usize) -> Result<Vec<u32>> {
    let bad = "Resultados UID SEARCH incompletos o ambiguos";
    let mut replies = rows.iter().filter(|s| {
        matches!(
            s.split_ascii_whitespace().nth(1),
            Some("SEARCH" | "ESEARCH")
        )
    });
    let reply = replies.next().ok_or(bad)?;
    if replies.next().is_some() {
        return Err(bad.into());
    }
    if reply == "* SEARCH" {
        return Ok(Vec::new());
    }
    if let Some(words) = reply.strip_prefix("* SEARCH ") {
        let mut uids = Vec::new();
        for word in words.split_ascii_whitespace() {
            if uids.len() == limit {
                return Err(bad.into());
            }
            uids.push(positive(word).ok_or(bad)?);
        }
        return Ok(uids);
    }
    let prefix = format!("* ESEARCH (TAG \"R{tag}\") ");
    let mut parts = reply
        .strip_prefix(&prefix)
        .ok_or(bad)?
        .split_ascii_whitespace();
    if parts.next() != Some("UID") {
        return Err(bad.into());
    }
    let mut count = None;
    let mut all = None;
    while let Some(field) = parts.next() {
        let value = parts.next().ok_or(bad)?;
        match field {
            "ALL" if all.is_none() => all = Some(expand(value, limit).ok_or(bad)?),
            "COUNT" if count.is_none() => count = Some(value.parse::<usize>().map_err(|_| bad)?),
            _ => return Err(bad.into()),
        }
    }
    let result = all.unwrap_or_default();
    if count.is_some_and(|n| n != result.len()) {
        return Err(bad.into());
    }
    Ok(result)
}

fn search(
    io: &mut BufReader<impl Read + Write>,
    info: &[String],
    (low, high): (u32, u32),
    older: bool,
    expected: u32,
    initial: bool,
) -> Result<(Vec<u32>, bool)> {
    // Limit the first lookup by sequence number, even for sparse UIDs.
    let query = if initial {
        let exists = info.iter().rev().find_map(|s| {
            s.strip_prefix("* ")?
                .strip_suffix(" EXISTS")?
                .parse::<u32>()
                .ok()
        });
        match exists {
            Some(0) => return Ok((Vec::new(), false)),
            Some(n) if n > PAGE => format!("UID SEARCH {}:*", n - PAGE + 1),
            _ => "UID SEARCH ALL".into(),
        }
    } else if high == 0 {
        "UID SEARCH ALL".into()
    } else if older {
        if low <= 1 {
            return Ok((Vec::new(), false));
        }
        format!("UID SEARCH UID 1:{}", low - 1)
    } else {
        format!("UID SEARCH UID {}:*", high.saturating_add(1))
    };
    let response = imap(io, 3, &query)?;
    check_validity(&response, expected)?;
    let mut uids = search_results(&response, 3, 1_000_000)?;
    // A reversed UID n:* range can include the last message again.
    uids.retain(|&uid| high == 0 || if older { uid < low } else { uid > high });
    uids.sort_unstable();
    uids.dedup();
    if initial || (older && high > 0) {
        uids.reverse();
    }
    let more = uids.len() > PAGE as usize;
    uids.truncate(PAGE as usize);
    if initial {
        uids.reverse();
    }
    Ok((uids, more))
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
    let (report, _) = download(io, account, db, older, &mailbox)?;
    let _ = command(io, "END LOGOUT");
    Ok(report)
}

pub(super) fn download(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    older: bool,
    mailbox: &Mailbox,
) -> Result<(Report, u32)> {
    download_with(io, account, db, older, mailbox, None)
}

impl Account {
    /// Download the unsynchronised history of one mailbox, using a single
    /// read-only connection and the same per-message checkpoints as F5.
    pub fn imap_history(
        &self,
        db: &Store,
        key: &str,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Report> {
        let wire = db.wire_name(&self.imap, key)?;
        let folder = if key == "inbox" {
            Mailbox::INBOX
        } else {
            Mailbox::remote(wire.as_deref().ok_or("Selecciona una carpeta IMAP")?, key)?
        };
        let io = &mut self.connect_imap()?;
        authenticate(io, self)?;
        let (report, _) = download_with(io, self, db, false, &folder, Some(&mut progress))?;
        let _ = command(io, "END LOGOUT");
        Ok(report)
    }
}

// Until the last UID is committed the cursor must describe one contiguous
// interval. Extend its upper edge in ascending order, then its lower edge
// in descending order. An empty profile starts with the most recent UID.
fn history_order(mut ids: Vec<u32>, low: u32, high: u32) -> Vec<u32> {
    ids.sort_unstable();
    ids.dedup();
    if high == 0 {
        ids.reverse();
    } else {
        ids.retain(|&id| id < low || id > high);
        let first = ids.partition_point(|&id| id < low);
        ids[..first].reverse();
        ids.rotate_left(first);
    }
    ids
}

// Another window may have progressed while FETCH was on the wire. Never
// rewind its cursor or claim an interval that this session hasn't examined.
fn checkpoint(db: &Store, key: &str, previous: &mut String, next: String) -> Result<()> {
    use crate::sqlite::Value::Text;
    let updated = db.connection().exec(
        "INSERT INTO settings(key,value) VALUES(?,?)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE settings.value=?",
        &[Text(key), Text(&next), Text(previous)],
    )?;
    if updated != 1 {
        return Err("Otra sincronización ha actualizado la carpeta. Vuelve a consultarla".into());
    }
    *previous = next;
    Ok(())
}

fn download_with(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    db: &Store,
    older: bool,
    mailbox: &Mailbox,
    mut progress: Option<&mut dyn FnMut(usize, usize) -> bool>,
) -> Result<(Report, u32)> {
    let info = imap(io, 2, &mailbox.select(false))?;
    let validity = validity(&info)?.ok_or("Falta UIDVALIDITY en IMAP")?;
    let key = cursor_key(account, validity, mailbox)?;
    flags::init(db)?;
    let recovery = Recovery::begin(db, account, mailbox, validity, &key)?;
    let mut cursor = db.setting(&key)?;
    let (mut low, mut high) = cursor
        .split_once(':')
        .and_then(|(l, h)| Some((l.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .filter(|(l, h)| *l > 0 && l <= h)
        .unwrap_or((0, 0));
    let (uids, more) = if progress.is_some() {
        let response = imap(io, 3, "UID SEARCH ALL")?;
        check_validity(&response, validity)?;
        let mut ids = history_order(search_results(&response, 3, 1_000_000)?, low, high);
        if recovery.is_some() && high == 0 {
            ids.reverse();
        }
        (ids, false)
    } else {
        search(
            io,
            &info,
            (low, high),
            older && recovery.is_none(),
            validity,
            high == 0 && cursor != "0:0",
        )?
    };
    let total = uids.len();
    // Distinguish an already checked empty mailbox from a first connection.
    // Every subsequent UID is new, even when a burst exceeds one page.
    if total == 0 && high == 0 && cursor.is_empty() {
        checkpoint(db, &key, &mut cursor, "0:0".into())?;
    }
    let mut report = Report::default();
    for (i, uid) in uids.into_iter().enumerate() {
        if let Some(check) = progress.as_mut()
            && !check(i, total)
        {
            return Ok((report, validity));
        }
        if flags::known(db, account, mailbox, validity, uid)? {
            report.duplicates += 1;
        } else {
            match fetch(io, i + 4, uid, validity)? {
                None => report.skipped += 1,
                Some(message) => {
                    let added = receive(
                        db,
                        &mut report,
                        &message.bytes,
                        message.flags.read,
                        message.flags.starred,
                        mailbox.local,
                        |id| flags::record(db, account, mailbox, id, validity, uid, message.flags),
                    )?;
                    if !added && let Some(scan) = &recovery {
                        scan.observe(db, mailbox.local, &message.bytes, uid, message.flags)?;
                    }
                }
            }
        }
        low = if low == 0 { uid } else { low.min(uid) };
        high = high.max(uid);
        checkpoint(db, &key, &mut cursor, format!("{low}:{high}"))?;
    }
    if !more && let Some(scan) = recovery {
        scan.finish(db, account, mailbox, validity)?;
    }
    Ok((report, validity))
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

#[cfg(test)]
mod history_tests {
    use super::*;
    use crate::transport::tests::{Script, account};
    #[test]
    fn cursor_expands_in_both_directions_without_gaps() {
        let ids = vec![5, 11, 8, 2, 7, 5, 16];
        assert_eq!(history_order(ids.clone(), 0, 0), [16, 11, 8, 7, 5, 2]);
        assert_eq!(history_order(ids, 7, 8), [11, 16, 5, 2]);
    }
    #[test]
    fn partial_history_resumes_at_the_next_lower_uid() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let a = account();
        let key = cursor_key(&a, 12, &Mailbox::INBOX).unwrap();
        for (uid, cursor) in [(7, "7:7"), (3, "3:7")] {
            let raw = format!("Subject: History {uid}\r\n\r\nText");
            let mut socket = Script::new(&format!(
                "* OK [UIDVALIDITY 12] ok\r\nR2 OK\r\n* SEARCH 3 7\r\nR3 OK\r\n* 1 FETCH (UID {uid} FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n",
                raw.len()
            ));
            let (report, _) = download_with(
                &mut BufReader::new(&mut socket),
                &a,
                &store,
                false,
                &Mailbox::INBOX,
                Some(&mut |i, _| i == 0),
            )
            .unwrap();
            assert_eq!(report.added, 1);
            assert_eq!(store.setting(&key).unwrap(), cursor);
            assert!(!socket.log().contains("STORE"));
        }
        assert_eq!(store.unread().unwrap(), 2);
    }
}

#[cfg(test)]
#[path = "imap/recovery_tests.rs"]
mod recovery_tests;

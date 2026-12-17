//! Single-account, implicit TLS only. Network work runs outside the UI thread.
//! The IMAP mailbox is never modified. The cursor is scoped to UIDVALIDITY.
use crate::{
    MAX_MESSAGE, Result, mail,
    store::{Report, Store},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

pub struct Account {
    pub email: String,
    pub imap: String,
    pub smtp: String,
    pub password: String,
}
impl Account {
    pub fn load(db: &Store) -> Result<Self> {
        Ok(Self {
            email: db.setting("email")?,
            imap: db.setting("imap")?,
            smtp: db.setting("smtp")?,
            password: String::new(),
        })
    }
    pub fn save(&self, db: &Store) -> Result<()> {
        if !mail::valid_address(&self.email) {
            return Err("Revisa la dirección de correo".into());
        }
        for name in [&self.imap, &self.smtp] {
            if !name.is_empty() {
                ServerName::try_from(name.as_str())
                    .map_err(|_| "Usa un nombre de servidor sin puerto ni protocolo")?;
            }
        }
        db.configure(&[
            ("email", &self.email),
            ("imap", &self.imap),
            ("smtp", &self.smtp),
        ])
    }
    fn connect(&self, host: &str, port: u16) -> Result<StreamOwned<ClientConnection, TcpStream>> {
        if !mail::valid_address(&self.email)
            || host.is_empty()
            || self.password.is_empty()
            || self.password.contains(['\n', '\r', '\0'])
        {
            return Err("Revisa la cuenta, el servidor y la contraseña de sesión".into());
        }
        let server = ServerName::try_from(host.to_string())?;
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        let config = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let tls = ClientConnection::new(Arc::new(config), server)?;
        let socket = (host, port)
            .to_socket_addrs()?
            .take(6)
            .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(8)).ok())
            .ok_or("Servidor inaccesible")?;
        socket.set_read_timeout(Some(Duration::from_secs(30)))?;
        socket.set_write_timeout(Some(Duration::from_secs(30)))?;
        Ok(StreamOwned::new(tls, socket))
    }
    pub fn sync(&self, db: &Store, older: bool) -> Result<Report> {
        self.imap_session(self.connect(&self.imap, 993)?, db, older)
    }
    pub fn send(&self, out: &mail::Outgoing) -> Result<()> {
        let recipients = out.recipients()?;
        self.smtp_session(self.connect(&self.smtp, 465)?, &recipients, out.wire())
    }
    fn imap_session(&self, io: impl Read + Write, db: &Store, older: bool) -> Result<Report> {
        let mut conn = BufReader::new(io);
        if !line(&mut conn)?.to_ascii_uppercase().starts_with("* OK ") {
            return Err("Saludo IMAP inesperado".into());
        }
        let password = self.password.replace('\\', "\\\\").replace('"', "\\\"");
        imap(
            &mut conn,
            1,
            &format!("LOGIN \"{}\" \"{password}\"", self.email),
        )?;
        let info = imap(&mut conn, 2, "EXAMINE INBOX")?;
        let validity = info
            .iter()
            .find_map(|s| {
                s.split_once("[UIDVALIDITY ")?
                    .1
                    .split(']')
                    .next()?
                    .parse::<u32>()
                    .ok()
            })
            .ok_or("Falta UIDVALIDITY en IMAP")?;
        let key = format!("uid/{}/{}/{validity}", self.imap, self.email);
        let cursor = db.setting(&key)?;
        let (mut low, mut high) = cursor
            .split_once(':')
            .and_then(|(l, h)| Some((l.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .unwrap_or((0, 0));
        // The initial search needs only the last 50 sequence numbers, even
        // when there are years of mail in the inbox.
        let exists = info.iter().find_map(|s| {
            s.strip_prefix("* ")?
                .strip_suffix(" EXISTS")?
                .parse::<u32>()
                .ok()
        });
        let query = if high == 0 {
            match exists {
                Some(0) => return Ok(Report::default()),
                Some(n) if n > 50 => format!("UID SEARCH {}:*", n - 49),
                _ => "UID SEARCH ALL".into(),
            }
        } else if older {
            if low <= 1 {
                return Ok(Report::default());
            }
            format!("UID SEARCH UID 1:{}", low - 1)
        } else {
            format!("UID SEARCH UID {}:*", high.saturating_add(1))
        };
        let response = imap(&mut conn, 3, &query)?;
        let mut uids: Vec<u32> = response
            .iter()
            .filter(|s| s.starts_with("* SEARCH "))
            .flat_map(|s| s.split_whitespace().skip(2))
            .filter_map(|s| s.parse::<u32>().ok())
            .filter(|&n| n > 0 && (high == 0 || if older { n < low } else { n > high }))
            .collect();
        uids.sort_unstable();
        uids.dedup();
        if high == 0 || older {
            uids.reverse();
        }
        uids.truncate(50);
        if high == 0 {
            uids.reverse()
        }
        let mut report = Report::default();
        for (i, uid) in uids.into_iter().enumerate() {
            let tag = i + 4;
            let limit = MAX_MESSAGE + 1;
            write!(
                conn.get_mut(),
                "R{tag} UID FETCH {uid} (UID FLAGS BODY.PEEK[]<0.{limit}>)\r\n"
            )?;
            conn.get_mut().flush()?;
            let mut got = false;
            let mut oversized = false;
            let mut flags = String::new();
            let mut bytes = Vec::new();
            loop {
                let response = line(&mut conn)?.to_ascii_uppercase();
                if done(&response, tag)? {
                    break;
                }
                if let Some((_, n)) = response.strip_suffix('}').and_then(|s| s.rsplit_once('{')) {
                    if got || !response.contains(" FETCH ") || !response.contains("BODY[]") {
                        return Err("Respuesta IMAP inesperada".into());
                    }
                    got = true;
                    let len = n.parse::<usize>()?;
                    if len > limit {
                        return Err("El servidor excedió el límite de descarga solicitado".into());
                    }
                    oversized = len > MAX_MESSAGE;
                    if oversized {
                        let count = std::io::copy(
                            &mut conn.by_ref().take(len as u64),
                            &mut std::io::sink(),
                        )?;
                        if count != len as u64 {
                            return Err("Descarga IMAP incompleta".into());
                        }
                    } else {
                        bytes.resize(len, 0);
                        conn.read_exact(&mut bytes)?;
                    }
                    flags = response;
                } else if got {
                    flags.push_str(&response);
                }
                if flags.len() > 2_000_000 {
                    return Err("Metadatos IMAP excesivos".into());
                }
            }
            if !got
                || !flags
                    .split([' ', ')', '('])
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|p| p[0] == "UID" && p[1].parse::<u32>() == Ok(uid))
            {
                return Err("UID ausente o inesperado en la descarga".into());
            }
            if oversized {
                report.skipped += 1;
            } else if db.receive(
                &bytes,
                flags.contains("\\SEEN"),
                flags.contains("\\FLAGGED"),
            )? {
                report.added += 1
            } else {
                report.duplicates += 1
            }
            low = if low == 0 { uid } else { low.min(uid) };
            high = high.max(uid);
            db.configure(&[(&key, &format!("{low}:{high}"))])?;
        }
        let _ = conn.get_mut().write_all(b"END LOGOUT\r\n");
        Ok(report)
    }
    fn smtp_session(&self, io: impl Read + Write, recipients: &[&str], raw: &[u8]) -> Result<()> {
        let mut conn = BufReader::new(io);
        smtp_reply(&mut conn, 220)?;
        let cap = smtp(&mut conn, "EHLO rustbird.local", 250)?;
        let auth: Vec<_> = cap
            .iter()
            .filter_map(|s| s.get(4..)?.strip_prefix("AUTH "))
            .flat_map(str::split_whitespace)
            .collect();
        if auth.contains(&"PLAIN") {
            let token = STANDARD.encode(format!("\0{}\0{}", self.email, self.password));
            smtp(&mut conn, &format!("AUTH PLAIN {token}"), 235)?;
        } else if auth.contains(&"LOGIN") {
            smtp(&mut conn, "AUTH LOGIN", 334)?;
            smtp(&mut conn, &STANDARD.encode(&self.email), 334)?;
            smtp(&mut conn, &STANDARD.encode(&self.password), 235)?;
        } else {
            return Err("Se necesita AUTH PLAIN o LOGIN por TLS".into());
        }
        smtp(&mut conn, &format!("MAIL FROM:<{}>", self.email), 250)?;
        for rcpt in recipients {
            smtp(&mut conn, &format!("RCPT TO:<{rcpt}>"), 250)?;
        }
        smtp(&mut conn, "DATA", 354)?;
        // The composer emits CRLF. Dot-stuff before sending a single terminator.
        let mut data = Vec::with_capacity(raw.len() + 5);
        for part in raw.split_inclusive(|&v| v == b'\n') {
            if part.starts_with(b".") {
                data.push(b'.');
            }
            data.extend_from_slice(part);
        }
        if !raw.ends_with(b"\r\n") {
            data.extend_from_slice(b"\r\n")
        }
        data.extend_from_slice(b".\r\n");
        conn.get_mut().write_all(&data)?;
        conn.get_mut().flush()?;
        smtp_reply(&mut conn, 250).map_err(|e| {
            format!("Entrega sin confirmar. Comprueba el servidor antes de reintentar ({e})")
        })?;
        let _ = conn.get_mut().write_all(b"QUIT\r\n");
        Ok(())
    }
}
fn line(input: &mut impl BufRead) -> Result<String> {
    let mut bytes = Vec::new();
    input.take(2_000_000).read_until(b'\n', &mut bytes)?;
    if !bytes.ends_with(b"\n") {
        return Err("Respuesta de servidor incompleta o excesiva".into());
    }
    Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
}
fn done(s: &str, tag: usize) -> Result<bool> {
    if s.starts_with("* BYE") {
        return Err("El servidor IMAP cerró la sesión".into());
    }
    if let Some(status) = s.strip_prefix(&format!("R{tag} ")) {
        if status.split_whitespace().next() != Some("OK") {
            return Err(format!("IMAP rechazó la operación R{tag}").into());
        }
        return Ok(true);
    }
    Ok(false)
}
fn imap(io: &mut BufReader<impl Read + Write>, tag: usize, cmd: &str) -> Result<Vec<String>> {
    write!(io.get_mut(), "R{tag} {cmd}\r\n")?;
    io.get_mut().flush()?;
    let mut reply = Vec::new();
    let mut size = 0;
    loop {
        let s = line(io)?.to_ascii_uppercase();
        if done(&s, tag)? {
            return Ok(reply);
        }
        size += s.len();
        if size > 4_000_000 || reply.len() >= 1024 {
            return Err("Demasiados resultados IMAP".into());
        }
        reply.push(s);
    }
}
fn smtp_reply(io: &mut impl BufRead, expected: u16) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    loop {
        let s = line(io)?.to_ascii_uppercase();
        if s.len() > 4096 || lines.len() > 100 {
            return Err("Respuesta SMTP excesiva".into());
        }
        let code = s
            .get(..3)
            .and_then(|v| v.parse::<u16>().ok())
            .ok_or("Respuesta SMTP incorrecta")?;
        if code != expected && !(code == 251 && expected == 250) {
            return Err(format!("SMTP {code}").into());
        }
        let last = s.as_bytes().get(3) != Some(&b'-');
        lines.push(s);
        if last {
            return Ok(lines);
        }
    }
}
fn smtp(io: &mut BufReader<impl Read + Write>, cmd: &str, expected: u16) -> Result<Vec<String>> {
    write!(io.get_mut(), "{cmd}\r\n")?;
    io.get_mut().flush()?;
    smtp_reply(io, expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{self, Cursor},
        path::Path,
    };
    struct Script {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Script {
        fn new(s: &str) -> Self {
            Self {
                input: Cursor::new(s.as_bytes().into()),
                output: vec![],
            }
        }
        fn log(&self) -> String {
            String::from_utf8(self.output.clone()).unwrap()
        }
    }
    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn account() -> Account {
        Account {
            email: "a@example.org".into(),
            password: "p\"s".into(),
            imap: "imap.example.org".into(),
            smtp: "smtp.example.org".into(),
        }
    }
    #[test]
    fn readonly_incremental() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let start =
            "* OK ready\r\nR1 OK\r\n* OK [UIDVALIDITY 4] ok\r\nR2 OK\r\n* SEARCH 10\r\nR3 OK\r\n";
        let raw = "Subject: From server\r\n\r\nhola";
        let mut s = Script::new(&format!(
            "{start}* 1 FETCH (UID 10 FLAGS (\\Seen \\Flagged) BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n",
            raw.len()
        ));
        assert_eq!(account().imap_session(&mut s, &db, false).unwrap().added, 1);
        assert!(s.log().contains("EXAMINE INBOX"));
        assert!(s.log().contains("BODY.PEEK[]"));
        assert_eq!(db.unread().unwrap(), 0);
        assert_eq!(db.list("starred", "", 0).unwrap().len(), 1);
        let mut second = Script::new(start);
        assert_eq!(
            account()
                .imap_session(&mut second, &db, false)
                .unwrap()
                .added,
            0
        );
        assert!(second.log().contains("UID SEARCH UID 11:*"));
    }
    #[test]
    fn initial_window_and_incomplete_download_never_advance_the_cursor() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let start = "* OK ready\r\nR1 OK\r\n* 100000 EXISTS\r\n* OK [UIDVALIDITY 5] ok\r\nR2 OK\r\n* SEARCH 100001\r\nR3 OK\r\n";
        let mut s = Script::new(&format!(
            "{start}* 100000 FETCH (UID 100001 FLAGS () BODY[]<0> {{123}}\r\npartial"
        ));
        assert!(account().imap_session(&mut s, &db, false).is_err());
        assert!(s.log().contains("R3 UID SEARCH 99951:*"));
        assert!(
            db.setting("uid/imap.example.org/a@example.org/5")
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.unread().unwrap(), 0);
    }
    #[test]
    fn credentials_are_not_saved() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        account().save(&db).unwrap();
        let result = Account::load(&db).unwrap();
        assert_eq!(result.email, account().email);
        assert!(result.password.is_empty());
        assert!(db.setting("password").unwrap().is_empty());
    }
    #[test]
    fn smtp_delivers_only_after_auth() {
        let mut s = Script::new(
            "220 hi\r\n250-server\r\n250 AUTH PLAIN\r\n235 ok\r\n250 ok\r\n250 ok\r\n354 send\r\n250 ok\r\n",
        );
        account()
            .smtp_session(&mut s, &["b@example.org"], b"Subject: hi\r\n\r\n.one\r\n")
            .unwrap();
        assert!(s.log().ends_with("\r\n..one\r\n.\r\nQUIT\r\n"));
        let mut s = Script::new("220 hi\r\n250 AUTH PLAIN\r\n535 invalid\r\n");
        assert!(
            account()
                .smtp_session(&mut s, &["b@example.org"], b"secret")
                .is_err()
        );
        assert!(!s.log().contains("secret"));
    }
}

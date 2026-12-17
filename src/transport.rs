//! IMAP, POP3 and SMTP. The only transport exposed to an account is a
//! certificate-verified TLS stream, including when a plaintext greeting is required.
use crate::{
    Result, mail,
    store::{Report, Store},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv6Addr, TcpStream, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

mod flags;
mod folders;
pub mod idle;
mod imap;
mod pop3;
pub mod reconcile;
mod smtp;

const TOKEN_REJECTED: &str =
    "Falló la autenticación XOAUTH2. Comprueba la cuenta y renueva el token de acceso";

#[derive(Debug)]
struct AuthenticationRejected(&'static str);

impl std::fmt::Display for AuthenticationRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for AuthenticationRejected {}

/// Suspend background checks after rejected credentials or an
/// unavailable authentication mechanism. A dropped connection can retry.
pub fn authentication_rejected(err: &(dyn std::error::Error + 'static)) -> bool {
    err.is::<AuthenticationRejected>()
}

#[derive(Clone)]
pub struct Account {
    pub email: String,
    pub imap: String,
    pub smtp: String,
    pub oauth: bool,
    /// Session-only password or, in XOAUTH2 mode, the raw access token.
    pub password: String,
}

impl Account {
    pub fn load(db: &Store) -> Result<Self> {
        Ok(Self {
            email: db.setting("email")?,
            imap: db.setting("imap")?,
            smtp: db.setting("smtp")?,
            oauth: db.setting("oauth2")? == "1",
            password: String::new(),
        })
    }

    pub fn validate(&self) -> Result<()> {
        if !mail::valid_address(&self.email) {
            return Err("Revisa la dirección de correo".into());
        }
        if !self.imap.is_empty() {
            Endpoint::incoming(&self.imap)?;
        }
        if !self.smtp.is_empty() {
            Endpoint::smtp(&self.smtp)?;
        }
        if self.oauth && !self.password.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(
                "Escribe solo el token de acceso, sin espacios ni el prefijo Bearer".into(),
            );
        }
        if self.password.contains(['\n', '\r', '\0']) {
            return Err("La contraseña contiene caracteres no admitidos".into());
        }
        Ok(())
    }

    pub fn save(&self, db: &Store) -> Result<()> {
        self.validate()?;
        db.configure(&[
            ("email", &self.email),
            ("imap", &self.imap),
            ("smtp", &self.smtp),
            ("oauth2", if self.oauth { "1" } else { "0" }),
        ])
    }

    fn connect(&self, endpoint: &Endpoint) -> Result<Connection> {
        self.validate()?;
        if self.password.is_empty() {
            if self.oauth {
                return Err("Introduce el token de acceso de esta sesión en la cuenta".into());
            }
            return Err(
                "Introduce la contraseña de sesión en la configuración de la cuenta".into(),
            );
        }
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        if roots.is_empty() {
            return Err("No se encontraron certificados de confianza en el sistema".into());
        }
        endpoint.connect(roots)
    }

    fn sasl_response(&self) -> String {
        if self.oauth {
            STANDARD.encode(format!(
                "user={}\x01auth=Bearer {}\x01\x01",
                self.email, self.password
            ))
        } else {
            STANDARD.encode(format!("\0{}\0{}", self.email, self.password))
        }
    }

    pub fn sync(&self, db: &Store, older: bool) -> Result<Report> {
        let endpoint = Endpoint::incoming(&self.imap)?;
        let mut conn = self.connect(&endpoint)?;
        match endpoint.protocol {
            Protocol::Pop3 => pop3::sync(&mut conn, self, db, older),
            Protocol::Imap => imap::sync(&mut conn, self, db, older, folders::Mailbox::INBOX),
            Protocol::Smtp => unreachable!(),
        }
    }

    fn connect_imap(&self) -> Result<Connection> {
        let endpoint = Endpoint::incoming(&self.imap)?;
        if endpoint.protocol != Protocol::Imap {
            return Err("Las cuentas POP3 no ofrecen carpetas IMAP".into());
        }
        self.connect(&endpoint)
    }

    /// Return the original server name and a decoded path for each selectable
    /// mailbox. Only the original name may be used for subsequent IMAP commands.
    pub fn imap_folders(&self) -> Result<Vec<(String, String)>> {
        folders::list(&mut self.connect_imap()?, self)
    }

    /// Download a page from a remote mailbox without modifying server flags.
    pub fn sync_imap_folder(
        &self,
        db: &Store,
        wire: &str,
        local_key: &str,
        older: bool,
    ) -> Result<Report> {
        let folder = folders::Mailbox::remote(wire, local_key)?;
        imap::sync(&mut self.connect_imap()?, self, db, older, folder)
    }

    /// Purely local check for the message menu. A server-side UIDVALIDITY
    /// check is still required on every push or pull.
    pub fn has_imap_link(&self, db: &Store, id: i64) -> bool {
        Endpoint::incoming(&self.imap).is_ok_and(|ep| ep.protocol == Protocol::Imap)
            && flags::Link::load(db, self, id).is_ok()
    }

    /// Explicit, single-message update. Normal sync never sends STORE.
    pub fn push_flags(&self, db: &Store, id: i64) -> Result<()> {
        let link = flags::Link::load(db, self, id)?;
        link.push(&mut self.connect_imap()?, db, self)
    }

    pub fn pull_flags(&self, db: &Store, id: i64) -> Result<()> {
        let link = flags::Link::load(db, self, id)?;
        link.pull(&mut self.connect_imap()?, db, self)
    }

    pub fn send(&self, out: &mail::Outgoing) -> Result<()> {
        let recipients = out.recipients()?;
        let mut conn = self.connect(&Endpoint::smtp(&self.smtp)?)?;
        smtp::send(&mut conn, self, &recipients, out.wire())
    }

    /// Only call after SMTP acceptance, for an explicitly selected IMAP
    /// destination. Failure to copy must never trigger another SMTP delivery.
    pub fn append_sent(&self, wire: &str, out: &mail::Outgoing) -> Result<()> {
        folders::quoted_remote(wire)
            .and_then(|mailbox| imap::append(&mut self.connect_imap()?, self, &mailbox, out))
            .map_err(|e| {
                format!("SMTP ya aceptó el mensaje. No vuelvas a enviarlo. Copia IMAP · {e}").into()
            })
    }
}

type Connection = BufReader<StreamOwned<ClientConnection, TcpStream>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Protocol {
    Imap,
    Pop3,
    Smtp,
}

struct Endpoint<'a> {
    host: &'a str,
    port: u16,
    protocol: Protocol,
    starttls: bool,
}

impl<'a> Endpoint<'a> {
    fn incoming(server: &'a str) -> Result<Self> {
        let (host, port) = parse_server(server, 993)?;
        let protocol = match port {
            995 | 110 => Protocol::Pop3,
            _ => Protocol::Imap,
        };
        Ok(Self {
            host,
            port,
            protocol,
            starttls: matches!(port, 143 | 110),
        })
    }

    fn smtp(server: &'a str) -> Result<Self> {
        let (host, port) = parse_server(server, 465)?;
        Ok(Self {
            host,
            port,
            protocol: Protocol::Smtp,
            starttls: port == 587,
        })
    }

    fn greeting(&self, io: &mut impl BufRead) -> Result<()> {
        match self.protocol {
            Protocol::Imap => imap::greeting(io),
            Protocol::Smtp => smtp::greeting(io),
            Protocol::Pop3 => pop3::greeting(io),
        }
    }

    fn upgrade(&self, socket: TcpStream) -> Result<TcpStream> {
        let mut io = BufReader::new(socket);
        self.greeting(&mut io)?;
        match self.protocol {
            Protocol::Imap => imap::starttls(&mut io)?,
            Protocol::Smtp => smtp::starttls(&mut io)?,
            Protocol::Pop3 => pop3::starttls(&mut io)?,
        }
        // Never interpret plaintext sent after the upgrade as an encrypted reply.
        if !io.buffer().is_empty() {
            return Err("Datos inesperados antes de iniciar TLS".into());
        }
        Ok(io.into_inner())
    }

    fn connect(&self, roots: RootCertStore) -> Result<Connection> {
        let config = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let server = ServerName::try_from(self.host.to_owned())?;
        let mut tls = ClientConnection::new(Arc::new(config), server)?;
        let mut socket = (self.host, self.port)
            .to_socket_addrs()
            .map_err(|_| "No se pudo resolver el nombre del servidor")?
            .take(6)
            .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(8)).ok())
            .ok_or("Servidor inaccesible. Revisa el nombre y el puerto")?;
        socket.set_read_timeout(Some(Duration::from_secs(30)))?;
        socket.set_write_timeout(Some(Duration::from_secs(30)))?;
        if self.starttls {
            socket = self.upgrade(socket)?;
        }
        tls.complete_io(&mut socket)
            .map_err(|e| format!("No se pudo establecer una conexión TLS verificada ({e})"))?;
        let mut conn = BufReader::new(StreamOwned::new(tls, socket));
        if !self.starttls {
            self.greeting(&mut conn)?;
        }
        Ok(conn)
    }
}

fn parse_server(server: &str, default: u16) -> Result<(&str, u16)> {
    let bad_host =
        "Indica el servidor sin protocolo, por ejemplo correo.ejemplo.es o correo.ejemplo.es:993";
    let bad_port = "El puerto debe ser un número entre 1 y 65535";
    let (host, port) = if let Some(ip) = server.strip_prefix('[') {
        let (host, suffix) = ip.split_once(']').ok_or(bad_host)?;
        host.parse::<Ipv6Addr>().map_err(|_| bad_host)?;
        (
            host,
            if suffix.is_empty() {
                None
            } else {
                Some(suffix.strip_prefix(':').ok_or(bad_host)?)
            },
        )
    } else if server.parse::<Ipv6Addr>().is_ok() {
        (server, None)
    } else {
        server
            .split_once(':')
            .map_or((server, None), |(host, port)| (host, Some(port)))
    };
    ServerName::try_from(host).map_err(|_| bad_host)?;
    let port = match port {
        None => default,
        Some(p) if p.bytes().all(|c| c.is_ascii_digit()) => {
            p.parse::<u16>().ok().filter(|n| *n > 0).ok_or(bad_port)?
        }
        _ => return Err(bad_port.into()),
    };
    Ok((host, port))
}

// A malformed message must not block synchronization forever. Database
// failures, in contrast, must leave the cursor on the last stored message.
fn receive(
    db: &Store,
    report: &mut Report,
    bytes: &[u8],
    read: bool,
    starred: bool,
    folder: &str,
    inserted: impl FnOnce(i64) -> Result<()>,
) -> Result<bool> {
    match db.receive_with(bytes, read, starred, folder, inserted) {
        Ok(true) => {
            report.added += 1;
            return Ok(true);
        }
        Ok(false) => report.duplicates += 1,
        Err(e) if e.downcast_ref::<mail::ParseError>().is_some() => report.skipped += 1,
        Err(e) => return Err(e),
    }
    Ok(false)
}

fn command(io: &mut BufReader<impl Read + Write>, cmd: &str) -> Result<()> {
    write!(io.get_mut(), "{cmd}\r\n")?;
    io.get_mut().flush()?;
    Ok(())
}

fn line(input: &mut impl BufRead, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    input.take(limit).read_until(b'\n', &mut bytes)?;
    let body = bytes
        .strip_suffix(b"\r\n")
        .ok_or("Respuesta de servidor incompleta o excesiva")?;
    if body.contains(&0) || body.contains(&b'\r') {
        return Err("Respuesta de servidor incorrecta".into());
    }
    Ok(String::from_utf8_lossy(body).into_owned())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tls_tests;

impl Account {
    pub fn uses_imap(&self) -> bool {
        Endpoint::incoming(&self.imap).is_ok_and(|ep| ep.protocol == Protocol::Imap)
    }
}

#[cfg(test)]
mod provider_tests;

//! Exercise real TCP sockets, STARTTLS boundaries, certificate checks and
//! the production protocol handlers. No trust store or profile is modified.
use super::*;
use crate::{MAX_MESSAGE, mail::Mail};
use rustls::{
    ServerConfig, ServerConnection,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{net::TcpListener, path::Path, process::Command, thread};

type Plain = BufReader<TcpStream>;
type Secure = BufReader<StreamOwned<ServerConnection, TcpStream>>;

fn tls(io: Plain, server: ServerConnection) -> Secure {
    assert!(io.buffer().is_empty());
    BufReader::new(StreamOwned::new(server, io.into_inner()))
}

fn serve(
    mut endpoint: Endpoint,
    server: impl FnOnce(Plain, ServerConnection) + Send + 'static,
    client: impl FnOnce(Result<Connection>),
) {
    // Generate a fresh test key in memory. Its single IP SAN also lets us
    // verify hostname mismatches against a certificate signed by a known root.
    let cert = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-noenc",
            "-subj",
            "/CN=loopback",
            "-days",
            "1",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-addext",
            "basicConstraints=critical,CA:FALSE",
            "-keyout",
            "-",
            "-out",
            "-",
        ])
        .output()
        .expect("Instala openssl para ejecutar las pruebas TLS");
    assert!(cert.status.success());
    let key = PrivateKeyDer::from_pem_slice(&cert.stdout).unwrap();
    let cert = CertificateDer::from_pem_slice(&cert.stdout).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // Only the TCP destination changes. Keep the TLS mode determined by the
    // account's normal, non-ephemeral port.
    endpoint.port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (socket, peer) = listener.accept().unwrap();
        assert!(peer.ip().is_loopback());
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        server(
            BufReader::new(socket),
            ServerConnection::new(Arc::new(config)).unwrap(),
        );
    });
    let result = endpoint.connect(roots);
    client(result);
    handle.join().unwrap();
}

fn put(io: &mut BufReader<impl Read + Write>, s: &str) {
    io.get_mut().write_all(s.as_bytes()).unwrap();
    io.get_mut().flush().unwrap();
}

fn expect(io: &mut impl BufRead, s: &str) {
    assert_eq!(line(io, 4096).unwrap(), s);
}

fn account(oauth: bool) -> Account {
    Account {
        email: "sender@example.org".into(),
        oauth,
        password: if oauth {
            "test.access-token"
        } else {
            "p@ssword"
        }
        .into(),
        imap: "127.0.0.1".into(),
        smtp: "127.0.0.1".into(),
    }
}

fn bearer() -> String {
    STANDARD.encode(b"user=sender@example.org\x01auth=Bearer test.access-token\x01\x01")
}

const MODES: [(bool, bool); 4] = [(true, false), (false, false), (true, true), (false, true)];

#[test]
fn smtp_implicit_and_starttls_negotiate_auth_inside_tls_and_hide_bcc() {
    for (starttls, oauth) in MODES {
        let mut a = account(oauth);
        if starttls {
            a.smtp.push_str(":587");
        }
        let out = mail::Outgoing::new(&Mail {
            sender: a.email.clone(),
            to: "to@example.org".into(),
            bcc: "private@example.org".into(),
            subject: "hola".into(),
            body: "prueba".into(),
            ..Default::default()
        })
        .unwrap();
        let data = out.wire().to_vec();
        serve(
            Endpoint::smtp(&a.smtp).unwrap(),
            move |mut plain, server| {
                if starttls {
                    put(&mut plain, "220 test\r\n");
                    expect(&mut plain, "EHLO rustbird.local");
                    put(&mut plain, "250-test\r\n250-AUTH LOGIN\r\n250 STARTTLS\r\n");
                    expect(&mut plain, "STARTTLS");
                    put(&mut plain, "220 proceed\r\n");
                }
                let mut io = tls(plain, server);
                if !starttls {
                    put(&mut io, "220 test\r\n");
                }
                expect(&mut io, "EHLO rustbird.local");
                put(&mut io, "250-test\r\n250 auth plain xoauth2\r\n");
                if oauth {
                    expect(&mut io, &format!("AUTH XOAUTH2 {}", bearer()));
                } else {
                    expect(
                        &mut io,
                        &format!(
                            "AUTH PLAIN {}",
                            STANDARD.encode(b"\0sender@example.org\0p@ssword")
                        ),
                    );
                }
                put(&mut io, "235 authenticated\r\n");
                expect(&mut io, "MAIL FROM:<sender@example.org>");
                put(&mut io, "250 ok\r\n");
                expect(&mut io, "RCPT TO:<to@example.org>");
                put(&mut io, "250 ok\r\n");
                expect(&mut io, "RCPT TO:<private@example.org>");
                put(&mut io, "251 forwarded\r\n");
                expect(&mut io, "DATA");
                put(&mut io, "354 send\r\n");
                let mut received = vec![0; data.len()];
                io.read_exact(&mut received).unwrap();
                assert_eq!(received, data);
                assert!(!String::from_utf8_lossy(&received).contains("private@example.org"));
                expect(&mut io, ".");
                put(&mut io, "250 queued\r\n");
                expect(&mut io, "QUIT");
            },
            |conn| {
                smtp::send(
                    &mut conn.unwrap(),
                    &a,
                    &out.recipients().unwrap(),
                    out.wire(),
                )
                .unwrap()
            },
        );
    }
}

#[test]
fn imap_implicit_and_starttls_download_and_store_by_uid() {
    for (starttls, oauth) in MODES {
        let mut a = account(oauth);
        if starttls {
            a.imap.push_str(":143");
        }
        let db = Store::open(Path::new(":memory:")).unwrap();
        let raw = "Subject: correo TLS\r\n\r\nhola";
        serve(
            Endpoint::incoming(&a.imap).unwrap(),
            move |mut plain, server| {
                if starttls {
                    put(&mut plain, "* OK ready\r\n");
                    expect(&mut plain, "R0 CAPABILITY");
                    put(
                        &mut plain,
                        "* CAPABILITY IMAP4rev1 STARTTLS LOGINDISABLED\r\nR0 OK\r\n",
                    );
                    expect(&mut plain, "R1 STARTTLS");
                    put(&mut plain, "R1 OK ready\r\n");
                }
                let mut io = tls(plain, server);
                if !starttls {
                    put(&mut io, "* OK ready\r\n");
                }
                expect(&mut io, "R0 CAPABILITY");
                if oauth {
                    put(
                        &mut io,
                        "* CAPABILITY IMAP4rev1 AUTH=PLAIN AUTH=XOAUTH2 SASL-IR\r\nR0 OK\r\n",
                    );
                    expect(&mut io, &format!("R1 AUTHENTICATE XOAUTH2 {}", bearer()));
                } else {
                    put(&mut io, "* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\nR0 OK\r\n");
                    expect(&mut io, "R1 AUTHENTICATE PLAIN");
                    put(&mut io, "+ \r\n");
                    expect(&mut io, &STANDARD.encode(b"\0sender@example.org\0p@ssword"));
                }
                put(&mut io, "R1 OK\r\n");
                expect(&mut io, "R2 EXAMINE INBOX");
                put(
                    &mut io,
                    "* 1 EXISTS\r\n* OK [UIDVALIDITY 13] ok\r\nR2 OK\r\n",
                );
                expect(&mut io, "R3 UID SEARCH ALL");
                put(&mut io, "* SEARCH 42\r\nR3 OK\r\n");
                expect(
                    &mut io,
                    &format!(
                        "R4 UID FETCH 42 (UID FLAGS BODY.PEEK[]<0.{}>)",
                        MAX_MESSAGE + 1
                    ),
                );
                put(
                    &mut io,
                    &format!(
                        "* 1 FETCH (BODY[]<0> {{{}}}\r\n{raw} UID 42 FLAGS (\\Flagged))\r\n* 2 FETCH (FLAGS (\\Seen))\r\nR4 OK\r\n",
                        raw.len()
                    ),
                );
                expect(&mut io, "END LOGOUT");
            },
            |conn| {
                assert_eq!(
                    imap::sync(&mut conn.unwrap(), &a, &db, false, folders::Mailbox::INBOX)
                        .unwrap()
                        .added,
                    1
                );
            },
        );
        assert_eq!(db.raw(1).unwrap(), raw.as_bytes());
        assert_eq!(db.unread().unwrap(), 1);
        assert!(db.list("starred", "", 0).unwrap().len() == 1);
        assert_eq!(
            db.setting(&format!("uid/{}/{}/13", a.imap, a.email))
                .unwrap(),
            "42:42"
        );
    }
}

#[test]
fn pop3_implicit_and_stls_preserve_binary_body_and_leave_mail_on_server() {
    for (starttls, oauth) in MODES {
        let mut a = account(oauth);
        a.imap = if starttls {
            "127.0.0.1:110"
        } else {
            "127.0.0.1:995"
        }
        .into();
        let db = Store::open(Path::new(":memory:")).unwrap();
        serve(
            Endpoint::incoming(&a.imap).unwrap(),
            move |mut plain, server| {
                if starttls {
                    put(&mut plain, "+OK ready\r\n");
                    expect(&mut plain, "CAPA");
                    put(&mut plain, "+OK\r\nSTLS\r\n.\r\n");
                    expect(&mut plain, "STLS");
                    put(&mut plain, "+OK\r\n");
                }
                let mut io = tls(plain, server);
                if !starttls {
                    put(&mut io, "+OK ready\r\n");
                }
                if oauth {
                    expect(&mut io, "CAPA");
                    put(&mut io, "+OK\r\nUSER\r\nSASL PLAIN XOAUTH2\r\n.\r\n");
                    expect(&mut io, "AUTH XOAUTH2");
                    put(&mut io, "+ \r\n");
                    expect(&mut io, &bearer());
                } else {
                    expect(&mut io, "USER sender@example.org");
                    put(&mut io, "+OK\r\n");
                    expect(&mut io, "PASS p@ssword");
                }
                put(&mut io, "+OK\r\n");
                expect(&mut io, "UIDL");
                put(&mut io, "+OK\r\n1 abc\r\n.\r\n");
                expect(&mut io, "LIST 1");
                put(&mut io, "+OK 1 24\r\n");
                expect(&mut io, "RETR 1");
                put(&mut io, "+OK\r\nSubject: POP\r\n\r\n..");
                io.get_mut().write_all(b"\xe9\r\n.\r\n").unwrap();
                io.get_mut().flush().unwrap();
                expect(&mut io, "QUIT");
            },
            |conn| {
                assert_eq!(
                    pop3::sync(&mut conn.unwrap(), &a, &db, false)
                        .unwrap()
                        .added,
                    1
                )
            },
        );
        assert_eq!(db.raw(1).unwrap(), b"Subject: POP\r\n\r\n.\xe9\r\n");
    }
}

#[test]
fn tls_rejects_an_incorrect_server_name_before_authentication() {
    serve(
        Endpoint::smtp("localhost").unwrap(),
        |mut io, mut server| {
            assert!(server.complete_io(io.get_mut()).is_err());
        },
        |conn| assert!(conn.err().unwrap().to_string().contains("TLS")),
    );
}

#[test]
fn starttls_is_mandatory_even_if_smtp_advertises_auth() {
    serve(
        Endpoint::smtp("127.0.0.1:587").unwrap(),
        |mut plain, _| {
            put(&mut plain, "220 hi\r\n");
            expect(&mut plain, "EHLO rustbird.local");
            put(&mut plain, "250 AUTH PLAIN\r\n");
            assert!(plain.fill_buf().unwrap().is_empty());
        },
        |conn| assert!(conn.err().unwrap().to_string().contains("STARTTLS")),
    );
}

#[test]
fn explicit_imap_flag_changes_over_tls_round_trip_only_the_two_requested_flags() {
    let a = account(true);
    let db = Store::open(Path::new(":memory:")).unwrap();
    let raw = b"Subject: probando marcas\r\n\r\nhola";
    db.receive(raw, true, true).unwrap();
    flags::init(&db).unwrap();
    flags::record(
        &db,
        &a,
        &folders::Mailbox::INBOX,
        raw,
        33,
        80,
        flags::Flags {
            read: true,
            starred: true,
        },
    )
    .unwrap();
    let id = db.received_id(raw, "inbox").unwrap().unwrap();
    for push in [true, false] {
        let link = flags::Link::load(&db, &a, id).unwrap();
        serve(
            Endpoint::incoming(&a.imap).unwrap(),
            move |plain, server| {
                let mut io = tls(plain, server);
                put(&mut io, "* OK ready\r\n");
                expect(&mut io, "R0 CAPABILITY");
                put(
                    &mut io,
                    "* CAPABILITY IMAP4rev1 AUTH=XOAUTH2 SASL-IR\r\nR0 OK\r\n",
                );
                expect(&mut io, &format!("R1 AUTHENTICATE XOAUTH2 {}", bearer()));
                put(&mut io, "R1 OK\r\n");
                if push {
                    expect(&mut io, "R2 SELECT INBOX");
                    put(
                        &mut io,
                        "* OK [UIDVALIDITY 33] mailbox\r\n* OK [PERMANENTFLAGS (\\Seen \\Flagged \\Answered)] flags\r\nR2 OK [READ-WRITE]\r\n",
                    );
                } else {
                    expect(&mut io, "R2 EXAMINE INBOX");
                    put(
                        &mut io,
                        "* OK [UIDVALIDITY 33] mailbox\r\nR2 OK [READ-ONLY]\r\n",
                    );
                }
                expect(&mut io, "R3 UID FETCH 80 (UID FLAGS)");
                put(
                    &mut io,
                    "* 1 FETCH (UID 80 FLAGS (\\Answered))\r\nR3 OK\r\n",
                );
                if push {
                    expect(&mut io, "R4 UID STORE 80 +FLAGS.SILENT (\\Seen \\Flagged)");
                    put(&mut io, "R4 OK\r\n");
                    expect(&mut io, "R5 UID FETCH 80 (UID FLAGS)");
                    put(
                        &mut io,
                        "* 1 FETCH (UID 80 FLAGS (\\Answered \\Flagged \\Seen))\r\nR5 OK\r\n",
                    );
                }
                expect(&mut io, "END LOGOUT");
            },
            |conn| {
                if push {
                    link.push(&mut conn.unwrap(), &db, &a).unwrap();
                } else {
                    link.pull(&mut conn.unwrap(), &db, &a).unwrap();
                }
            },
        );
        let item = db.list("inbox", "", 0).unwrap().pop().unwrap();
        assert_eq!((item.read, item.starred), (push, push));
    }
}

#[test]
fn append_sent_over_tls_uses_the_public_message_without_blind_recipients() {
    let a = account(true);
    let out = mail::Outgoing::new(&Mail {
        sender: a.email.clone(),
        to: "to@example.org".into(),
        bcc: "private@example.org, hidden@example.org".into(),
        subject: "Copia en Enviados".into(),
        body: "prueba".into(),
        ..Default::default()
    })
    .unwrap();
    let data = out.wire().to_vec();
    let mailbox = folders::quoted_remote("Enviados/\"A&APE-o\"").unwrap();
    serve(
        Endpoint::incoming(&a.imap).unwrap(),
        move |plain, server| {
            let mut io = tls(plain, server);
            put(&mut io, "* OK ready\r\n");
            expect(&mut io, "R0 CAPABILITY");
            put(
                &mut io,
                "* CAPABILITY IMAP4rev1 AUTH=XOAUTH2 SASL-IR\r\nR0 OK\r\n",
            );
            expect(&mut io, &format!("R1 AUTHENTICATE XOAUTH2 {}", bearer()));
            put(&mut io, "R1 OK\r\n");
            expect(&mut io, "R2 CAPABILITY");
            put(
                &mut io,
                &format!(
                    "* CAPABILITY IMAP4rev1 APPENDLIMIT={}\r\nR2 OK\r\n",
                    data.len()
                ),
            );
            expect(
                &mut io,
                &format!(
                    "R3 APPEND \"Enviados/\\\"A&APE-o\\\"\" (\\Seen) {{{}}}",
                    data.len()
                ),
            );
            put(&mut io, "+ ready\r\n");
            let mut received = vec![0; data.len()];
            io.read_exact(&mut received).unwrap();
            assert_eq!(received, data);
            let text = String::from_utf8_lossy(&received);
            assert!(!text.contains("Bcc:"));
            assert!(!text.contains("private@example.org"));
            assert!(!text.contains("hidden@example.org"));
            expect(&mut io, "");
            put(
                &mut io,
                "* 5 EXISTS\r\nR3 OK [APPENDUID 13 44] accepted\r\n",
            );
            expect(&mut io, "END LOGOUT");
        },
        |conn| imap::append(&mut conn.unwrap(), &a, &mailbox, &out).unwrap(),
    );
}

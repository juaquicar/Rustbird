use super::*;
use std::{
    io::{self, Cursor},
    path::Path,
};
pub(super) struct Script {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}
impl Script {
    pub(super) fn new(s: &str) -> Self {
        Self {
            input: Cursor::new(s.as_bytes().into()),
            output: vec![],
        }
    }
    pub(super) fn log(&self) -> String {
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
pub(super) fn account() -> Account {
    Account {
        email: "a@example.org".into(),
        oauth: false,
        password: "p\"s".into(),
        imap: "imap.example.org".into(),
        smtp: "smtp.example.org".into(),
    }
}
#[test]
fn readonly_incremental() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let start = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* OK [UIDVALIDITY 4] ok\r\nR2 OK\r\n* SEARCH 10\r\nR3 OK\r\n";
    let raw = "Subject: From server\r\n\r\nhola";
    let mut s = Script::new(&format!(
        "{start}* 1 FETCH (UID 10 FLAGS (\\Seen \\Flagged) BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n",
        raw.len()
    ));
    assert_eq!(
        imap::sync(
            &mut BufReader::new(&mut s),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .unwrap()
        .added,
        1
    );
    assert!(s.log().contains("EXAMINE INBOX"));
    assert!(s.log().contains("BODY.PEEK[]"));
    assert_eq!(db.unread().unwrap(), 0);
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 1);
    let mut second = Script::new(start);
    assert_eq!(
        imap::sync(
            &mut BufReader::new(&mut second),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .unwrap()
        .added,
        0
    );
    assert!(second.log().contains("UID SEARCH UID 11:*"));
}
#[test]
fn initial_window_and_incomplete_download_never_advance_the_cursor() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let start = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* 100000 EXISTS\r\n* OK [UIDVALIDITY 5] ok\r\nR2 OK\r\n* SEARCH 100001\r\nR3 OK\r\n";
    let mut s = Script::new(&format!(
        "{start}* 100000 FETCH (UID 100001 FLAGS () BODY[]<0> {{123}}\r\npartial"
    ));
    assert!(
        imap::sync(
            &mut BufReader::new(&mut s),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .is_err()
    );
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
        "250-server\r\n250 AUTH PLAIN\r\n235 ok\r\n250 ok\r\n250 ok\r\n354 send\r\n250 ok\r\n",
    );
    smtp::send(
        &mut BufReader::new(&mut s),
        &account(),
        &["b@example.org"],
        b"Subject: hi\r\n\r\n.one\r\n",
    )
    .unwrap();
    assert!(s.log().ends_with("\r\n..one\r\n.\r\nQUIT\r\n"));
    let mut s = Script::new("250 AUTH PLAIN\r\n535 invalid\r\n");
    assert!(
        smtp::send(
            &mut BufReader::new(&mut s),
            &account(),
            &["b@example.org"],
            b"secret"
        )
        .is_err()
    );
    assert!(!s.log().contains("secret"));
}

#[test]
fn explicit_ports_and_ipv6_have_unambiguous_tls_modes() {
    for (name, host, port, upgrade) in [
        ("correo.es", "correo.es", 993, false),
        ("correo.es:143", "correo.es", 143, true),
        ("127.0.0.1:2993", "127.0.0.1", 2993, false),
        ("[2001:db8::1]:143", "2001:db8::1", 143, true),
        ("2001:db8::1", "2001:db8::1", 993, false),
    ] {
        let endpoint = Endpoint::incoming(name).unwrap();
        assert_eq!(
            (endpoint.host, endpoint.port, endpoint.starttls),
            (host, port, upgrade)
        );
        assert_eq!(endpoint.protocol, Protocol::Imap);
    }
    assert_eq!(Endpoint::smtp("smtp.example.org").unwrap().port, 465);
    assert!(Endpoint::smtp("smtp.example.org:587").unwrap().starttls);
    for name in [
        "",
        "foo:",
        "foo:0",
        "foo:65536",
        "foo:+143",
        "foo:143:25",
        "imap://foo",
        ":123",
        "foo bar",
        "foo@bar",
        "[foo]:993",
        "foo\n:993",
    ] {
        assert!(Endpoint::incoming(name).is_err(), "{name:?}");
        assert!(Endpoint::smtp(name).is_err(), "{name:?}");
    }
    let mut a = account();
    a.password = "pass\r\nDELE 1".into();
    assert!(a.validate().is_err());
}

#[test]
fn imap_uses_distinct_cursors_and_resumes_after_partial_failure() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let start = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* OK [UIDVALIDITY 4] ok\r\nR2 OK\r\n";
    let raw = "Subject: primero\r\n\r\nhola";
    let mut io = Script::new(&format!(
        "{start}* SEARCH 10 11\r\nR3 OK\r\n* 1 FETCH (UID 10 FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n* 2 FETCH (UID 11 FLAGS () BODY[] {{123}}\r\npartial",
        raw.len()
    ));
    assert!(
        imap::sync(
            &mut BufReader::new(&mut io),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .is_err()
    );
    assert_eq!(
        db.setting("uid/imap.example.org/a@example.org/4").unwrap(),
        "10:10"
    );
    assert!(io.log().contains("R1 LOGIN \"a@example.org\" \"p\\\"s\""));
    let mut a = account();
    a.imap.push_str(":993");
    for (identity, expected) in [("a@example.org", "UID 11:*"), ("b@example.org", "ALL")] {
        a.email = identity.into();
        let mut io = Script::new(&format!("{start}* SEARCH\r\nR3 OK\r\n"));
        imap::sync(
            &mut BufReader::new(&mut io),
            &a,
            &db,
            false,
            folders::Mailbox::INBOX,
        )
        .unwrap();
        assert!(io.log().contains(&format!("UID SEARCH {expected}")));
    }
}

#[test]
fn imap_skips_bad_mime_but_does_not_skip_database_failures() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let start = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* OK [UIDVALIDITY 4] ok\r\nR2 OK\r\n";
    let raw = "Subject: segundo\r\n\r\nhola";
    let mut io = Script::new(&format!(
        "{start}* SEARCH 10 11\r\nR3 OK\r\n* 1 FETCH (UID 10 FLAGS () BODY[] {{3}}\r\nbad)\r\nR4 OK\r\n* 2 FETCH (UID 11 FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR5 OK\r\n",
        raw.len()
    ));
    let report = imap::sync(
        &mut BufReader::new(&mut io),
        &account(),
        &db,
        false,
        folders::Mailbox::INBOX,
    )
    .unwrap();
    assert_eq!((report.added, report.skipped), (1, 1));
    db.connection().exec("PRAGMA query_only=ON", &[]).unwrap();
    let mut io = Script::new(&format!(
        "{start}* SEARCH 12\r\nR3 OK\r\n* 3 FETCH (UID 12 FLAGS () BODY[] {{{}}}\r\n{raw}!)\r\nR4 OK\r\n",
        raw.len() + 1
    ));
    assert!(
        imap::sync(
            &mut BufReader::new(&mut io),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .is_err()
    );
    assert_eq!(
        db.setting("uid/imap.example.org/a@example.org/4").unwrap(),
        "10:11"
    );
}

#[test]
fn refuses_missing_upgrade_and_disabled_login() {
    let mut io = Script::new("* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\nR0 OK\r\n");
    assert!(imap::starttls(&mut BufReader::new(&mut io)).is_err());
    assert_eq!(io.log(), "R0 CAPABILITY\r\n");
    let mut io = Script::new("+OK\r\nUSER\r\n.\r\n");
    assert!(pop3::starttls(&mut BufReader::new(&mut io)).is_err());
    assert_eq!(io.log(), "CAPA\r\n");
    let mut io = Script::new("250 STARTTLS\r\n454 unavailable\r\n");
    assert!(smtp::starttls(&mut BufReader::new(&mut io)).is_err());
    assert_eq!(io.log(), "EHLO rustbird.local\r\nSTARTTLS\r\n");
    let mut io = Script::new("* CAPABILITY IMAP4rev1 LOGINDISABLED\r\nR0 OK\r\n");
    let db = Store::open(Path::new(":memory:")).unwrap();
    assert!(
        imap::sync(
            &mut BufReader::new(&mut io),
            &account(),
            &db,
            false,
            folders::Mailbox::INBOX
        )
        .is_err()
    );
    assert_eq!(io.log(), "R0 CAPABILITY\r\n");
}

#[test]
fn smtp_login_disconnect_after_data_and_definite_rejection_are_distinct() {
    for (last, expected) in [
        ("", "Entrega sin confirmar"),
        ("550 blocked\r\n", "SMTP 550"),
    ] {
        let mut io = Script::new(&format!(
            "250 AUTH=LOGIN\r\n334 user\r\n334 password\r\n235 ok\r\n250 ok\r\n250 ok\r\n354 send\r\n{last}"
        ));
        let err = smtp::send(
            &mut BufReader::new(&mut io),
            &account(),
            &["a@example.org"],
            b".first\r\n..second\r\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains(expected));
        assert_eq!(io.log().matches("DATA\r\n").count(), 1);
        assert!(io.log().ends_with("..first\r\n...second\r\n.\r\n"));
    }
}

#[test]
fn smtp_fails_closed_on_broken_multiline_replies_or_partial_recipient_refusal() {
    for script in [
        "250-AUTH PLAIN\r\n251 AUTH LOGIN\r\n",
        "250oops\r\n",
        "250-AUTH PLAIN\r\n250 SIZE 1\r\n",
        "250 AUTH PLAIN\r\n235 ok\r\n250 ok\r\n250 ok\r\n550 rejected\r\n",
    ] {
        let mut io = Script::new(script);
        assert!(
            smtp::send(
                &mut BufReader::new(&mut io),
                &account(),
                &["a@example.org", "b@example.org"],
                b"secret"
            )
            .is_err()
        );
        assert!(!io.log().contains("DATA"));
        assert!(!io.log().contains("secret"));
    }
}

#[test]
fn pop3_uidl_survives_renumbering_and_aborted_retrieval() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let mut a = account();
    a.imap = "pop.example.org:995".into();
    let start = "+OK\r\n+OK\r\n+OK\r\n";
    let mut io = Script::new(&format!(
        "{start}1 first\r\n2 second\r\n3 third\r\n.\r\n+OK 1 40000000\r\n+OK 2 50\r\n+OK\r\nSubject: second\r\n\r\nbody\r\n.\r\n+OK 3 50\r\n+OK\r\nSubject: partial\r\n"
    ));
    assert!(pop3::sync(&mut BufReader::new(&mut io), &a, &db, false).is_err());
    assert!(!io.log().contains("RETR 1"));
    assert_eq!(db.unread().unwrap(), 1);
    let mut io = Script::new(&format!(
        "{start}1 second\r\n2 third\r\n.\r\n+OK 2 50\r\n+OK\r\nSubject: third\r\n\r\nbody\r\n.\r\n"
    ));
    let report = pop3::sync(&mut BufReader::new(&mut io), &a, &db, false).unwrap();
    assert_eq!(report.added, 1);
    assert!(!io.log().contains("RETR 1"));
    assert!(io.log().ends_with("RETR 2\r\nQUIT\r\n"));
    assert_eq!(db.unread().unwrap(), 2);
}

#[test]
fn imap_list_preserves_wire_names_and_decodes_nested_paths() {
    let mut io = Script::new(concat!(
        "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n",
        "* LIST (\\HasChildren) \"/\" inbox\r\n",
        "* list () \"/\" INBOX\r\n",
        "* LIST (\\Noselect \\HasChildren) \".\" {5}\r\nPadre\r\n",
        "* LIST (\\NONEXISTENT) \"/\" \"Gone\"\r\n",
        "* LIST (\\HasNoChildren) \".\" \"Padre.A&APE-o &- fotos\"\r\n",
        "* LIST () \"/\" \"&U,BTFw-/&ZeVnLIqe-/&2D3c7A-\"\r\n",
        "* LIST () NIL \"Prueba \\\"2026\\\" \\\\ X\"\r\n",
        "* LIST () \"/\" {9}\r\nMi Correo\r\n",
        "R2 OK\r\n",
    ));
    let result = folders::list(&mut BufReader::new(&mut io), &account()).unwrap();
    let expected = [
        ("INBOX", "INBOX"),
        ("Padre.A&APE-o &- fotos", "Padre / Año & fotos"),
        ("&U,BTFw-/&ZeVnLIqe-/&2D3c7A-", "台北 / 日本語 / 📬"),
        ("Prueba \"2026\" \\ X", "Prueba \"2026\" \\ X"),
        ("Mi Correo", "Mi Correo"),
    ];
    assert_eq!(
        result,
        expected.map(|(wire, display)| (wire.to_string(), display.to_string()))
    );
    assert!(io.log().ends_with("R2 LIST \"\" \"*\"\r\nEND LOGOUT\r\n"));
}

#[test]
fn imap_folder_sync_is_readonly_and_keeps_cursors_separate() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    let start = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* OK [UIDVALIDITY 4] ok\r\nR2 OK\r\n";
    db.configure(&[("uid/imap.example.org/a@example.org/4", "1:500")])
        .unwrap();
    let first = db.ensure_folder("IMAP / Año").unwrap();
    let second = db.ensure_folder("IMAP / Archivo").unwrap();
    for (wire, key, exam) in [
        ("A&APE-o", &first, "EXAMINE \"A&APE-o\""),
        ("A \"B\" \\ C", &second, "EXAMINE \"A \\\"B\\\" \\\\ C\""),
    ] {
        let raw = format!("Subject: {wire}\r\n\r\nhola");
        let mut io = Script::new(&format!(
            "{start}* SEARCH 10\r\nR3 OK\r\n* 1 FETCH (UID 10 FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n",
            raw.len(),
        ));
        let target = || folders::Mailbox::remote(wire, key).unwrap();
        let report = imap::sync(&mut BufReader::new(&mut io), &a, &db, false, target()).unwrap();
        assert_eq!(report.added, 1);
        assert!(
            io.log()
                .contains(&format!("R2 {exam}\r\nR3 UID SEARCH ALL\r\n"))
        );
        assert!(io.log().contains("BODY.PEEK[]"));
        assert_eq!(db.list(key, "", 0).unwrap().len(), 1);
        for (older, range) in [(true, "1:9"), (false, "11:*")] {
            let mut io = Script::new(&format!("{start}* SEARCH\r\nR3 OK\r\n"));
            imap::sync(&mut BufReader::new(&mut io), &a, &db, older, target()).unwrap();
            assert!(io.log().contains(&format!("R3 UID SEARCH UID {range}\r\n")));
        }
    }
    assert_eq!(
        db.setting("uid/imap.example.org/a@example.org/4").unwrap(),
        "1:500"
    );
    assert_eq!(db.unread().unwrap(), 0);
}

#[test]
fn unsafe_folder_names_and_pop_accounts_are_rejected_before_connection() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let mut a = account();
    for wire in ["", "Inbox", "x\r\nR3 DELETE y", "x\0abc"] {
        assert!(a.sync_imap_folder(&db, wire, "local", false).is_err());
    }
    a.imap = "127.0.0.1:995".into();
    assert!(a.imap_folders().is_err());
    assert!(a.sync_imap_folder(&db, "Archive", "local", false).is_err());
}

#[test]
fn imap_list_rejects_truncated_or_oversized_literals() {
    for value in ["{42}\r\nabc", "{999999999}\r\n", "\"unfinished\r\n"] {
        let mut io = Script::new(&format!(
            "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n* LIST () \"/\" {value}"
        ));
        assert!(folders::list(&mut BufReader::new(&mut io), &account()).is_err());
    }
}

fn token_account() -> Account {
    Account {
        oauth: true,
        password: "test-token.only".into(),
        ..account()
    }
}

#[test]
fn xoauth2_persists_only_the_preference_and_rejects_embedded_fields() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let mut a = token_account();
    a.save(&db).unwrap();
    let loaded = Account::load(&db).unwrap();
    assert!(loaded.oauth);
    assert!(loaded.password.is_empty());
    assert_eq!(db.setting("oauth2").unwrap(), "1");
    let values = db
        .connection()
        .query("SELECT value FROM settings", &[], |r| r.text(0))
        .unwrap();
    assert!(
        !values
            .iter()
            .any(|s| s.contains(&a.password) || s.contains(&a.sasl_response()))
    );
    for invalid in ["Bearer token", "test-token\x01host=other", "abc\r\n"] {
        a.password = invalid.into();
        assert!(a.validate().is_err());
    }
    account().save(&db).unwrap();
    assert!(!Account::load(&db).unwrap().oauth);
    assert_eq!(db.setting("oauth2").unwrap(), "0");
}

#[test]
fn xoauth2_never_downgrades_or_sends_the_token_without_support() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = token_account();
    let mut io = Script::new("* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\nR0 OK\r\n");
    assert!(imap::authenticate(&mut BufReader::new(&mut io), &a).is_err());
    assert_eq!(io.log(), "R0 CAPABILITY\r\n");
    let mut io = Script::new("250 AUTH PLAIN LOGIN\r\n");
    assert!(
        smtp::send(
            &mut BufReader::new(&mut io),
            &a,
            &["a@example.org"],
            b"test"
        )
        .is_err()
    );
    assert_eq!(io.log(), "EHLO rustbird.local\r\n");
    let mut io = Script::new("+OK\r\nUSER\r\nSASL PLAIN LOGIN\r\n.\r\n");
    assert!(pop3::sync(&mut BufReader::new(&mut io), &a, &db, false).is_err());
    assert_eq!(io.log(), "CAPA\r\n");
}

#[test]
fn xoauth2_error_challenges_get_only_an_empty_reply_without_exposing_server_data() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = token_account();
    let mut io = Script::new(
        "* CAPABILITY IMAP4rev1 AUTH=XOAUTH2 AUTH=PLAIN\r\nR0 OK\r\n+ \r\n+ test-token.only\r\nR1 NO\r\n",
    );
    let error = imap::authenticate(&mut BufReader::new(&mut io), &a).unwrap_err();
    assert_eq!(error.to_string(), TOKEN_REJECTED);
    assert!(io.log().ends_with(&format!(
        "R1 AUTHENTICATE XOAUTH2\r\n{}\r\n\r\n",
        a.sasl_response()
    )));
    let mut io =
        Script::new("250 AUTH XOAUTH2 PLAIN LOGIN\r\n334 test-token.only\r\n535 invalid\r\n");
    let error = smtp::send(
        &mut BufReader::new(&mut io),
        &a,
        &["a@example.org"],
        b"test",
    )
    .unwrap_err();
    assert_eq!(error.to_string(), TOKEN_REJECTED);
    assert!(
        io.log()
            .ends_with(&format!("AUTH XOAUTH2 {}\r\n\r\n", a.sasl_response()))
    );
    let mut io =
        Script::new("+OK\r\nSASL PLAIN XOAUTH2\r\n.\r\n+ \r\n+ test-token.only\r\n-ERR\r\n");
    let error = pop3::sync(&mut BufReader::new(&mut io), &a, &db, false).unwrap_err();
    assert_eq!(error.to_string(), TOKEN_REJECTED);
    assert!(
        io.log()
            .ends_with(&format!("AUTH XOAUTH2\r\n{}\r\n\r\n", a.sasl_response()))
    );
}

#[test]
fn smtp_long_access_tokens_use_a_continuation_and_can_be_replaced() {
    let mut a = token_account();
    a.password = "t".repeat(900);
    let mut io = Script::new("250 AUTH XOAUTH2\r\n334 \r\n535 invalid\r\n");
    assert!(
        smtp::send(
            &mut BufReader::new(&mut io),
            &a,
            &["a@example.org"],
            b"test"
        )
        .is_err()
    );
    assert!(
        io.log()
            .ends_with(&format!("AUTH XOAUTH2\r\n{}\r\n", a.sasl_response()))
    );
    let old = a.sasl_response();
    a.password = "replacement".into();
    let mut io = Script::new(
        "250 AUTH XOAUTH2\r\n235 ok\r\n250 ok\r\n250 ok\r\n354 send\r\n250 accepted\r\n",
    );
    smtp::send(
        &mut BufReader::new(&mut io),
        &a,
        &["a@example.org"],
        b"test",
    )
    .unwrap();
    assert!(!io.log().contains(&old));
    assert!(io.log().contains(&a.sasl_response()));
}

pub(super) const FLAGS_AUTH: &str = "* CAPABILITY IMAP4rev1\r\nR0 OK\r\nR1 OK\r\n";
pub(super) const FLAGS_SELECT: &str = "* OK [UIDVALIDITY 13] mailbox\r\nR2 OK [READ-WRITE]\r\n";
const FLAGS_FETCH: &str = "* 1 FETCH (UID 42 FLAGS (\\Seen \\Answered Important))\r\nR3 OK\r\n";
const LINK_RAW: &str = "Subject: Marcas\r\n\r\ntexto";

pub(super) fn receive_link(db: &Store, a: &Account, mailbox: folders::Mailbox, uid: u32) -> i64 {
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 13] ok\r\nR2 OK\r\n* SEARCH {uid}\r\nR3 OK\r\n* 1 FETCH (UID {uid} FLAGS () BODY[] {{{}}}\r\n{LINK_RAW})\r\nR4 OK\r\n",
        LINK_RAW.len(),
    ));
    let local = mailbox.local;
    imap::sync(&mut BufReader::new(&mut io), a, db, false, mailbox).unwrap();
    assert!(!io.log().contains(" STORE "));
    db.received_id(LINK_RAW.as_bytes(), local).unwrap().unwrap()
}

#[test]
fn push_only_updates_changed_flags_of_the_exact_uid_and_verifies_the_result() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    db.action(id, "star").unwrap();
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}{FLAGS_SELECT}{FLAGS_FETCH}R4 OK\r\nR5 OK\r\n* 2 FETCH (FLAGS (\\Flagged \\Answered Important) UID 42)\r\nR6 OK\r\n"
    ));
    let link = flags::Link::load(&db, &a, id).unwrap();
    link.push(&mut BufReader::new(&mut io), &db, &a).unwrap();
    assert!(io.log().ends_with(concat!(
        "R2 SELECT INBOX\r\nR3 UID FETCH 42 (UID FLAGS)\r\n",
        "R4 UID STORE 42 +FLAGS.SILENT (\\Flagged)\r\n",
        "R5 UID STORE 42 -FLAGS.SILENT (\\Seen)\r\n",
        "R6 UID FETCH 42 (UID FLAGS)\r\nEND LOGOUT\r\n",
    )));
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}{FLAGS_SELECT}* 1 FETCH (UID 42 FLAGS (\\Flagged))\r\nR3 OK\r\n"
    ));
    link.push(&mut BufReader::new(&mut io), &db, &a).unwrap();
    assert!(!io.log().contains(" STORE "));
}

#[test]
fn pull_updates_only_the_linked_message_even_for_identical_data_in_different_folders() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    let inbox = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    let local = db.ensure_folder("IMAP/Enviados").unwrap();
    let folder = folders::Mailbox::remote("Sent Items", &local).unwrap();
    let sent = receive_link(&db, &a, folder, 42);
    assert_ne!(inbox, sent);
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 13] ok\r\nR2 OK [READ-ONLY]\r\n* 2 FETCH (UID 18 FLAGS ())\r\n* 1 FETCH (FLAGS (\\Seen \\Flagged \\Answered UID) UID 42)\r\nR3 OK\r\n"
    ));
    let link = flags::Link::load(&db, &a, sent).unwrap();
    link.pull(&mut BufReader::new(&mut io), &db, &a).unwrap();
    assert!(
        io.log().ends_with(
            "R2 EXAMINE \"Sent Items\"\r\nR3 UID FETCH 42 (UID FLAGS)\r\nEND LOGOUT\r\n"
        )
    );
    let remote = db.list(&local, "", 0).unwrap().pop().unwrap();
    assert!(remote.starred && remote.read);
    let inbox = db.list("inbox", "", 0).unwrap().pop().unwrap();
    assert!(!inbox.starred && !inbox.read);
    assert_eq!(db.raw(sent).unwrap(), LINK_RAW.as_bytes());
}

#[test]
fn imap_links_are_never_taken_from_an_import_or_another_account() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    db.save(LINK_RAW.as_bytes(), "inbox", None).unwrap();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    assert!(flags::Link::load(&db, &a, id).is_err());
    let db = Store::open(Path::new(":memory:")).unwrap();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    let mut other = account();
    other.email = "b@example.org".into();
    assert_eq!(receive_link(&db, &other, folders::Mailbox::INBOX, 9), id);
    assert!(flags::Link::load(&db, &other, id).is_err());
    other.email = a.email.clone();
    other.imap = "other.example.org".into();
    assert!(flags::Link::load(&db, &other, id).is_err());
    other.imap = "imap.example.org:143".into();
    assert!(flags::Link::load(&db, &other, id).is_err());
    assert!(flags::Link::load(&db, &a, id).is_ok());
    db.action(id, "archive").unwrap();
    assert!(flags::Link::load(&db, &a, id).is_err());
}

#[test]
fn stale_missing_ambiguous_or_readonly_targets_never_receive_a_store_command() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    let link = flags::Link::load(&db, &a, id).unwrap();
    for response in [
        "R2 OK [READ-WRITE]\r\n".into(),
        "* OK [UIDVALIDITY 22] different\r\nR2 OK [READ-WRITE]\r\n".into(),
        "* OK [UIDVALIDITY 13] ok\r\nR2 OK [READ-ONLY]\r\n".into(),
        format!("* OK [UIDVALIDITY 22] different\r\n{FLAGS_SELECT}"),
        format!("* OK [PERMANENTFLAGS (\\Flagged)] restricted\r\n{FLAGS_SELECT}{FLAGS_FETCH}"),
        format!("{FLAGS_SELECT}* 1 FETCH (UID 43 FLAGS (UID 42 \\Seen))\r\nR3 OK\r\n"),
        format!("{FLAGS_SELECT}* OK [UIDVALIDITY 19] changed\r\n{FLAGS_FETCH}"),
        format!("{FLAGS_SELECT}* 1 FETCH (UID 42 FLAGS ())\r\n{FLAGS_FETCH}"),
        format!("{FLAGS_SELECT}R3 OK\r\n"),
    ] {
        let mut io = Script::new(&format!("{FLAGS_AUTH}{response}"));
        assert!(link.push(&mut BufReader::new(&mut io), &db, &a).is_err());
        assert!(!io.log().contains(" STORE "));
    }
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 22] changed\r\nR2 OK\r\n{FLAGS_FETCH}"
    ));
    assert!(link.pull(&mut BufReader::new(&mut io), &db, &a).is_err());
    assert_eq!(db.unread().unwrap(), 1);
}

#[test]
fn flags_reject_unconfirmed_changes_and_concurrent_local_updates() {
    let db = Store::open(Path::new(":memory:")).unwrap();
    let a = account();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    let link = flags::Link::load(&db, &a, id).unwrap();
    for response in [
        "R4 NO permission denied\r\n",
        "R4 OK\r\n* 1 FETCH (UID 42 FLAGS (\\Seen))\r\nR5 OK\r\n",
        "R4 OK\r\nR5 OK\r\n",
    ] {
        let mut io = Script::new(&format!(
            "{FLAGS_AUTH}{FLAGS_SELECT}{FLAGS_FETCH}{response}"
        ));
        assert!(link.push(&mut BufReader::new(&mut io), &db, &a).is_err());
        assert!(io.log().contains("UID STORE 42 -FLAGS.SILENT (\\Seen)"));
    }
    db.action(id, "star").unwrap();
    let mut io = Script::new(&format!("{FLAGS_AUTH}{FLAGS_SELECT}{FLAGS_FETCH}"));
    assert!(link.pull(&mut BufReader::new(&mut io), &db, &a).is_err());
    assert_eq!(db.unread().unwrap(), 1);
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 1);
    let mut io = Script::new(&format!("{FLAGS_AUTH}{FLAGS_SELECT}{FLAGS_FETCH}"));
    assert!(link.push(&mut BufReader::new(&mut io), &db, &a).is_err());
    assert!(!io.log().contains(" STORE "));
}

#[test]
fn inbox_rules_can_move_linked_messages_without_interrupting_sync() {
    let a = account();
    let db = Store::open(Path::new(":memory:")).unwrap();
    assert!(!a.has_imap_link(&db, 1));
    assert!(
        db.connection()
            .query(
                "SELECT 1 FROM sqlite_schema WHERE name='imap_links'",
                &[],
                |_| (),
            )
            .unwrap()
            .is_empty()
    );
    crate::rules::run(&db, |_, _| {
        serde_json::json!({"rows":[{
            "name":"Archivar", "enabled":true, "field":"subject", "needle":"marcas",
            "folder":"archive", "read":false, "star":false
        }]})
    })
    .unwrap();
    let id = receive_link(&db, &a, folders::Mailbox::INBOX, 42);
    assert_eq!(db.list("archive", "", 0).unwrap()[0].id, id);
    assert!(!a.has_imap_link(&db, id));
    assert_eq!(
        db.setting("uid/imap.example.org/a@example.org/13").unwrap(),
        "42:42"
    );
    db.action(id, "restore").unwrap();
    db.connection().exec("PRAGMA query_only=ON", &[]).unwrap();
    assert!(a.has_imap_link(&db, id));
}

#[test]
fn append_does_not_send_message_data_before_continuation_or_above_server_limit() {
    let a = account();
    let out = mail::Outgoing::new(&mail::Mail {
        sender: a.email.clone(),
        to: "other@example.org".into(),
        subject: "Copia".into(),
        ..Default::default()
    })
    .unwrap();
    let mailbox = folders::quoted_remote("Sent").unwrap();
    for reply in [
        "* CAPABILITY IMAP4rev1 APPENDLIMIT=5\r\nR2 OK\r\n",
        "* CAPABILITY IMAP4rev1\r\nR2 OK\r\nR3 NO [TRYCREATE] missing\r\n",
        "* CAPABILITY IMAP4rev1\r\nR2 OK\r\nR3 OK unexpected\r\n",
        "* CAPABILITY IMAP4rev1\r\nR2 OK\r\n* BYE\r\n",
    ] {
        let mut io = Script::new(&format!("{FLAGS_AUTH}{reply}"));
        assert!(imap::append(&mut BufReader::new(&mut io), &a, &mailbox, &out).is_err());
        assert!(!io.log().contains("Message-ID:"));
        assert!(!io.log().contains("CREATE"));
        if reply.contains("APPENDLIMIT") {
            assert!(!io.log().contains("R3 APPEND"));
        }
    }
}

#[test]
fn append_requires_tagged_confirmation_and_never_retries_an_ambiguous_copy() {
    let mut a = account();
    let out = mail::Outgoing::new(&mail::Mail {
        sender: a.email.clone(),
        to: "other@example.org".into(),
        ..Default::default()
    })
    .unwrap();
    let mailbox = folders::quoted_remote("Sent").unwrap();
    for (reply, expected) in [
        ("", "sin confirmar"),
        ("R5 OK\r\n", "sin confirmar"),
        ("R3 NO [OVERQUOTA] full\r\n", "rechazó"),
    ] {
        let mut io = Script::new(&format!(
            "{FLAGS_AUTH}* CAPABILITY IMAP4rev1\r\nR2 OK\r\n+ ready\r\n{reply}"
        ));
        let err = imap::append(&mut BufReader::new(&mut io), &a, &mailbox, &out).unwrap_err();
        assert!(err.to_string().contains(expected));
        assert_eq!(io.log().matches("R3 APPEND").count(), 1);
        assert_eq!(io.log().matches("Message-ID:").count(), 1);
    }
    a.password.clear();
    for invalid in ["INBOX", "", "Enviados\r\nR4 DELETE A"] {
        let err = a.append_sent(invalid, &out).unwrap_err().to_string();
        assert!(err.contains("No vuelvas a enviarlo"));
        assert!(err.contains("Nombre de carpeta"));
    }
}

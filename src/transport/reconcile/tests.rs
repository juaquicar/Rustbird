use super::*;
use crate::transport::{
    authentication_rejected,
    tests::{FLAGS_AUTH, FLAGS_SELECT, Script, account, receive_link},
};
use std::path::Path;

pub(super) fn profile() -> Store {
    let db = Store::open(Path::new(":memory:")).unwrap();
    flags::init(&db).unwrap();
    db
}

pub(super) fn add(db: &Store, uid: u32) -> i64 {
    let raw = format!("Subject: Message {uid}\r\n\r\nBody");
    db.receive(raw.as_bytes(), false, false).unwrap();
    let id = db.received_id(raw.as_bytes(), "inbox").unwrap().unwrap();
    flags::record(
        db,
        &account(),
        &Mailbox::INBOX,
        id,
        13,
        uid,
        Flags {
            read: false,
            starred: false,
        },
    )
    .unwrap();
    id
}

fn run(db: &Store, response: &str) -> (Result<Changes>, String) {
    let mut io = Script::new(&format!("{FLAGS_AUTH}{response}"));
    let changes = reconcile(&mut BufReader::new(&mut io), &account(), db, Mailbox::INBOX);
    (changes, io.log())
}

#[test]
fn auth_rejection_is_distinct_from_temporary_server_failure_and_network_loss() {
    for (caps, response, expected) in [
        ("IMAP4rev1", "R1 NO wrong password\r\n", true),
        ("AUTH=PLAIN", "R1 NO [AUTHENTICATIONFAILED] login\r\n", true),
        ("AUTH=PLAIN", "+\r\nR1 BAD disabled\r\n", true),
        ("IMAP4rev1 LOGINDISABLED", "", true),
        ("IMAP4rev1", "R1 NO [UNAVAILABLE] try later\r\n", false),
        ("IMAP4rev1", "* BYE\r\n", false),
        ("IMAP4rev1", "", false),
    ] {
        let mut io = Script::new(&format!("* CAPABILITY {caps}\r\nR0 OK\r\n{response}"));
        let err = imap::authenticate(&mut BufReader::new(&mut io), &account()).unwrap_err();
        assert_eq!(authentication_rejected(err.as_ref()), expected);
    }
}

#[test]
fn combines_independent_changes_batches_by_flag_and_repeats_without_writing() {
    let db = profile();
    let ids = [add(&db, 10), add(&db, 13)];
    db.bulk(&ids, "star").unwrap();
    let current = "* 1 FETCH (FLAGS (\\Seen \\Answered UID) UID 10)\r\n* 2 FETCH (UID 13 FLAGS (\\Deleted Other))\r\n";
    let confirmed = "* 2 FETCH (UID 13 FLAGS (\\Flagged \\Deleted Other))\r\n* 1 FETCH (UID 10 FLAGS (\\Seen \\Flagged))\r\n";
    let (result, log) = run(
        &db,
        &format!("{FLAGS_SELECT}{current}R3 OK\r\nR4 OK\r\n{confirmed}R5 OK\r\n"),
    );
    assert_eq!(
        result.unwrap(),
        Changes {
            pulled: 1,
            pushed: 2,
            ..Default::default()
        }
    );
    assert!(log.ends_with(concat!(
        "R2 SELECT INBOX\r\nR3 UID FETCH 10,13 (UID FLAGS)\r\n",
        "R4 UID STORE 10,13 +FLAGS.SILENT (\\Flagged)\r\n",
        "R5 UID FETCH 10,13 (UID FLAGS)\r\nEND LOGOUT\r\n"
    )));
    assert_eq!(db.unread().unwrap(), 1);
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 2);
    let (result, log) = run(&db, &format!("{FLAGS_SELECT}{confirmed}R3 OK\r\n"));
    assert_eq!(result.unwrap(), Changes::default());
    assert!(!log.contains(" STORE "));
    db.action(ids[0], "unread").unwrap();
    let (result, log) = run(
        &db,
        &format!(
            "{FLAGS_SELECT}{confirmed}R3 OK\r\nR4 OK\r\n* 1 FETCH (UID 10 FLAGS (\\Flagged))\r\nR5 OK\r\n"
        ),
    );
    assert_eq!(result.unwrap().pushed, 1);
    assert!(log.contains("UID STORE 10 -FLAGS.SILENT (\\Seen)"));
}

#[test]
fn rules_and_pre_upgrade_disagreements_never_leak_into_automatic_store() {
    let db = profile();
    crate::rules::run(&db, |_, _| {
        serde_json::json!({"rows":[{
            "name":"Importantes","enabled":true,"field":"subject","needle":"marcas",
            "folder":"","read":true,"star":true
        }]})
    })
    .unwrap();
    let id = receive_link(&db, &account(), Mailbox::INBOX, 42);
    let fetch = format!("{FLAGS_SELECT}* 1 FETCH (UID 42 FLAGS ())\r\nR3 OK\r\n");
    let (result, log) = run(&db, &fetch);
    assert_eq!(result.unwrap(), Changes::default());
    assert_eq!(db.list("starred", "", 0).unwrap()[0].id, id);
    assert_eq!(db.unread().unwrap(), 0);
    assert!(!log.contains(" STORE "));
    db.connection()
        .exec("DROP TABLE imap_baselines", &[])
        .unwrap();
    let (result, log) = run(&db, &fetch);
    assert_eq!(result.unwrap().conflicts, 1);
    assert!(!log.contains(" STORE "));
    db.action(id, "unread").unwrap();
    let (result, log) = run(
        &db,
        &format!("{FLAGS_SELECT}* 1 FETCH (UID 42 FLAGS (\\Seen))\r\nR3 OK\r\n"),
    );
    assert_eq!(result.unwrap().conflicts, 1);
    assert_eq!(db.unread().unwrap(), 1);
    assert!(!log.contains(" STORE "));
}

#[test]
fn missing_uid_needs_explicit_absence_and_retains_source_tags_and_independent_identity() {
    let db = profile();
    let id = add(&db, 77);
    let raw = db.raw(id).unwrap();
    db.set_tag(&[id], 1, true).unwrap();
    for response in [
        "R4 OK\r\n",
        "* SEARCH 77\r\nR4 OK\r\n",
        "* SEARCH 80\r\nR4 OK\r\n",
        "* SEARCH\r\n* SEARCH\r\nR4 OK\r\n",
        "* SEARCH\r\nR4 OK [UIDVALIDITY 33]\r\n",
        "* SEARCH\r\nR4 NO\r\n",
        "* SEARCH\r\n",
    ] {
        let (result, log) = run(&db, &format!("{FLAGS_SELECT}R3 OK\r\n{response}"));
        assert!(result.is_err());
        assert!(log.contains("R4 UID SEARCH UID 77"));
        assert!(account().has_imap_link(&db, id));
        assert_eq!(db.unread().unwrap(), 1);
    }
    let (result, log) = run(
        &db,
        &format!("{FLAGS_SELECT}R3 OK\r\n* SEARCH\r\nR4 OK\r\n"),
    );
    assert_eq!(
        result.unwrap(),
        Changes {
            recovered: 1,
            ..Default::default()
        }
    );
    assert!(!log.contains(" STORE "));
    assert!(!account().has_imap_link(&db, id));
    assert_eq!(db.unread().unwrap(), 0);
    let folder = db.ensure_folder(RECOVERY).unwrap();
    let item = db.list(&folder, "", 0).unwrap().pop().unwrap();
    assert_eq!((item.id, item.tags), (id, 2));
    assert_eq!(db.raw(id).unwrap(), raw);
    assert!(db.receive(&raw, false, false).unwrap());
}

#[test]
fn stale_links_read_only_select_and_unconfirmed_changes_keep_pending_edits() {
    let db = profile();
    let id = add(&db, 8);
    db.action(id, "star").unwrap();
    for response in [
        "* OK [UIDVALIDITY 99]\r\nR2 OK [READ-WRITE]\r\n",
        "* OK [UIDVALIDITY 13]\r\nR2 OK [READ-ONLY]\r\n* 1 FETCH (UID 8 FLAGS ())\r\nR3 OK\r\n",
        "* OK [UIDVALIDITY 13]\r\n* OK [PERMANENTFLAGS (\\Seen)]\r\nR2 OK [READ-WRITE]\r\n* 1 FETCH (UID 8 FLAGS ())\r\nR3 OK\r\n",
    ] {
        let (result, log) = run(&db, response);
        assert_eq!(result.unwrap().conflicts, 1);
        assert!(!log.contains("STORE"));
    }
    for response in [
        format!("* NO [UIDNOTSTICKY]\r\n{FLAGS_SELECT}"),
        format!(
            "{FLAGS_SELECT}* 1 FETCH (UID 8 FLAGS ())\r\n* 1 FETCH (UID 8 FLAGS (\\Seen))\r\nR3 OK\r\n"
        ),
        format!("{FLAGS_SELECT}* 1 FETCH (UID 8 FLAGS ())\r\n* OK [UIDVALIDITY 1]\r\nR3 OK\r\n"),
    ] {
        let (result, log) = run(&db, &response);
        assert!(result.is_err());
        assert!(!log.contains("STORE"));
    }
    let before = format!("{FLAGS_SELECT}* 1 FETCH (UID 8 FLAGS ())\r\nR3 OK\r\nR4 OK\r\n");
    let (result, log) = run(&db, &format!("{before}R5 OK\r\n"));
    assert_eq!(result.unwrap().conflicts, 1);
    assert!(log.contains("UID STORE 8"));
    let (result, log) = run(
        &db,
        &format!("{before}* 1 FETCH (UID 8 FLAGS (\\Flagged))\r\nR5 OK\r\n"),
    );
    assert_eq!(result.unwrap().pushed, 1);
    assert!(log.contains("UID STORE 8"));
}

#[test]
fn batches_are_bounded_and_do_not_include_locally_moved_mail() {
    let db = profile();
    let mut response = FLAGS_SELECT.to_owned();
    for uid in 1..=(BATCH as u32 + 1) {
        add(&db, uid);
        response.push_str(&format!("* {uid} FETCH (UID {uid} FLAGS ())\r\n"));
        if uid == BATCH as u32 {
            response.push_str("R3 OK\r\n");
        }
    }
    response.push_str("R4 OK\r\n");
    let moved = add(&db, 999);
    db.action(moved, "archive").unwrap();
    let (result, log) = run(&db, &response);
    assert_eq!(result.unwrap(), Changes::default());
    assert_eq!(log.matches("UID FETCH ").count(), 2);
    assert!(!log.contains("999"));
    assert!(log.contains(&format!("R4 UID FETCH {} (UID FLAGS)", BATCH + 1)));
}

#[test]
fn edit_during_fetch_prevents_both_upload_and_cache_overwrite() {
    struct DuringFetch<'a> {
        io: Script,
        db: &'a Store,
        id: i64,
    }
    impl Read for DuringFetch<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.io.read(buf)
        }
    }
    impl Write for DuringFetch<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.io.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.io.log().ends_with("UID FETCH 42 (UID FLAGS)\r\n") {
                self.db.action(self.id, "star").unwrap();
            }
            Ok(())
        }
    }
    for pending in [false, true] {
        let db = profile();
        let id = add(&db, 42);
        if pending {
            db.action(id, "read").unwrap();
        }
        let flags = if pending { "" } else { "\\Seen" };
        let mut io = DuringFetch {
            io: Script::new(&format!(
                "{FLAGS_AUTH}{FLAGS_SELECT}* 1 FETCH (UID 42 FLAGS ({flags}))\r\nR3 OK\r\n"
            )),
            db: &db,
            id,
        };
        let result = reconcile(
            &mut BufReader::new(&mut io),
            &account(),
            &db,
            Mailbox::INBOX,
        );
        assert_eq!(result.unwrap_err().to_string(), CHANGED);
        assert!(!io.io.log().contains(" STORE "));
        let link = Link::load(&db, &account(), id).unwrap();
        assert_eq!(link.local.read, pending);
        assert!(link.local.starred);
    }
}

#[test]
fn extended_search_requires_correlated_uid_results_and_bounds_range_expansion() {
    let parse = |row: &str| imap::search_results(&[row.into()], 4, 4);
    assert_eq!(
        parse("* ESEARCH (TAG \"R4\") UID ALL 10:12,44 COUNT 4").unwrap(),
        [10, 11, 12, 44]
    );
    assert!(parse("* ESEARCH (TAG \"R4\") UID").unwrap().is_empty());
    assert!(
        parse("* ESEARCH (TAG \"R4\") UID COUNT 0")
            .unwrap()
            .is_empty()
    );
    for row in [
        "* ESEARCH (TAG \"R5\") UID",
        "* ESEARCH (TAG \"R4\") ALL 42",
        "* ESEARCH UID COUNT 0",
        "* ESEARCH (TAG \"R4\") UID ALL 1:4294967295",
        "* ESEARCH (TAG \"R4\") UID COUNT 1",
        "* ESEARCH (TAG \"R4\") UID ALL 42 COUNT 0",
    ] {
        assert!(parse(row).is_err());
    }
}

#[test]
fn combined_check_authenticates_once_and_downloads_before_reconciling() {
    let db = profile();
    let raw = "Subject: Mail\r\n\r\nTest";
    let mut stream = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 13] ok\r\nR2 OK\r\n* SEARCH 40\r\nR3 OK\r\n* 1 FETCH (UID 40 FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n{FLAGS_SELECT}* 1 FETCH (UID 40 FLAGS (\\Seen))\r\nR3 OK\r\n",
        raw.len()
    ));
    let (report, changes) = download_and_reconcile(
        &mut BufReader::new(&mut stream),
        &account(),
        &db,
        Mailbox::INBOX,
        false,
    )
    .unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(changes.pulled, 1);
    assert_eq!(db.unread().unwrap(), 0);
    let output = stream.log();
    assert_eq!(output.matches("R1 LOGIN").count(), 1);
    assert_eq!(output.matches("LOGOUT").count(), 1);
    assert!(output.find("EXAMINE").unwrap() < output.find("SELECT").unwrap());
}

#[test]
fn reset_relinks_exact_sources_and_starts_fresh_flag_baselines() {
    let db = profile();
    let a = account();
    let id = add(&db, 12);
    db.action(id, "star").unwrap();
    db.set_tag(&[id], 3, true).unwrap();
    let raw = String::from_utf8(db.raw(id).unwrap()).unwrap();
    let reset = "* OK [UIDVALIDITY 30] ok\r\nR2 OK [READ-WRITE]\r\n";
    let mut stream = Script::new(&format!(
        "{FLAGS_AUTH}{reset}* SEARCH 8\r\nR3 OK\r\n* 1 FETCH (UID 8 FLAGS (\\Seen) BODY[] {{{}}}\r\n{raw})\r\nR4 OK\r\n{reset}* 1 FETCH (UID 8 FLAGS (\\Seen))\r\nR3 OK\r\n",
        raw.len(),
    ));
    let (report, changes) = download_and_reconcile(
        &mut BufReader::new(&mut stream),
        &a,
        &db,
        Mailbox::INBOX,
        false,
    )
    .unwrap();
    assert_eq!((report.added, report.duplicates), (0, 1));
    assert_eq!(changes, Changes::default());
    assert!(!stream.log().contains(" STORE "));
    let linked = Link::load(&db, &a, id).unwrap();
    assert_eq!((linked.validity, linked.uid), (30, 8));
    assert!(!linked.local.read && linked.local.starred);
    assert_eq!(db.list("inbox", "", 0).unwrap()[0].tags, 8);
    assert_eq!(db.raw(id).unwrap(), raw.as_bytes());
}

#[test]
fn change_between_examine_and_select_aborts_before_flag_commands() {
    let db = profile();
    let id = add(&db, 12);
    db.action(id, "star").unwrap();
    let mut stream = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 30] ok\r\nR2 OK\r\n* SEARCH\r\nR3 OK\r\n{FLAGS_SELECT}* 1 FETCH (UID 12 FLAGS ())\r\nR3 OK\r\n"
    ));
    assert!(
        download_and_reconcile(
            &mut BufReader::new(&mut stream),
            &account(),
            &db,
            Mailbox::INBOX,
            false
        )
        .is_err()
    );
    assert!(!stream.log().contains("UID FETCH"));
    assert!(!stream.log().contains(" STORE "));
    assert_eq!(db.list("starred", "", 0).unwrap()[0].id, id);
}

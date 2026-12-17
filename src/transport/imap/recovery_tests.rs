use super::*;
use crate::transport::{
    flags::Link,
    tests::{Script, account, receive_link},
};

fn profile() -> Store {
    Store::open(std::path::Path::new(":memory:")).unwrap()
}

fn page(range: std::ops::RangeInclusive<u32>, body: impl Fn(u32) -> String) -> Script {
    let mut rows = format!(
        "* {} EXISTS\r\n* OK [UIDVALIDITY 19]\r\nR2 OK\r\n* SEARCH",
        range.end()
    );
    for id in range.clone() {
        rows.push_str(&format!(" {id}"));
    }
    rows.push_str("\r\nR3 OK\r\n");
    for (i, id) in range.take(PAGE as usize).enumerate() {
        let raw = body(id);
        rows.push_str(&format!(
            "* {id} FETCH (UID {id} FLAGS () BODY[] {{{}}}\r\n{raw})\r\nR{} OK\r\n",
            raw.len(),
            i + 4
        ));
    }
    Script::new(&rows)
}

fn sync_page(db: &Store, io: &mut Script) -> Report {
    download(
        &mut BufReader::new(io),
        &account(),
        db,
        false,
        &Mailbox::INBOX,
    )
    .unwrap()
    .0
}

#[test]
fn empty_mailbox_followed_by_one_idle_burst_drains_in_order() {
    let db = profile();
    let mut empty = Script::new("* 0 EXISTS\r\n* OK [UIDVALIDITY 19]\r\nR2 OK\r\n");
    assert!(!sync_page(&db, &mut empty).full_imap_page());
    for (first, count) in [(1, 50), (51, 50), (101, 2)] {
        let mut io = page(first..=102, |uid| {
            format!("Subject: Burst {uid}\r\n\r\ntext")
        });
        let report = sync_page(&db, &mut io);
        assert_eq!(report.added, count);
        assert_eq!(report.full_imap_page(), count == 50);
        assert!(io.log().contains(&format!("R4 UID FETCH {first} ")));
    }
    assert_eq!(db.unread().unwrap(), 102);
}

#[test]
fn duplicate_across_pages_stays_unlinked_in_new_generation() {
    let db = profile();
    let a = account();
    let id = receive_link(&db, &a, Mailbox::INBOX, 42);
    let raw = String::from_utf8(db.raw(id).unwrap()).unwrap();
    let mut first = page(
        1..=51,
        |uid| if uid == 1 { raw.clone() } else { "bad".into() },
    );
    let report = sync_page(&db, &mut first);
    assert!(report.full_imap_page());
    assert_eq!((report.skipped, report.duplicates), (49, 1));
    assert_eq!(Link::load(&db, &a, id).unwrap().validity, 13);
    let mut second = page(51..=51, |_| raw.clone());
    assert_eq!(sync_page(&db, &mut second).duplicates, 1);
    assert_eq!(Link::load(&db, &a, id).unwrap().validity, 13);
    assert_eq!(db.unread().unwrap(), 1);
    let mut again = Script::new("* OK [UIDVALIDITY 19]\r\nR2 OK\r\n* SEARCH 51\r\nR3 OK\r\n");
    assert_eq!(sync_page(&db, &mut again).added, 0);
    assert!(again.log().contains("UID SEARCH UID 52:*"));
}

#[test]
fn interrupted_recovery_resumes_without_claiming_unrelated_or_edited_mail() {
    for changed in [false, true] {
        let db = profile();
        let a = account();
        let id = receive_link(&db, &a, Mailbox::INBOX, 42);
        let raw = String::from_utf8(db.raw(id).unwrap()).unwrap();
        let imported = "Subject: Imported\r\n\r\ntext";
        let local = db.save(imported.as_bytes(), "inbox", None).unwrap();
        let mut first = page(1..=2, |_| raw.clone());
        let (result, _) = download_with(
            &mut BufReader::new(&mut first),
            &a,
            &db,
            false,
            &Mailbox::INBOX,
            Some(&mut |i, _| i == 0),
        )
        .unwrap();
        assert_eq!(result.duplicates, 1);
        assert_eq!(Link::load(&db, &a, id).unwrap().validity, 13);
        if changed {
            db.action(id, "read").unwrap();
        }
        let mut second = page(2..=2, |_| imported.to_string());
        assert_eq!(sync_page(&db, &mut second).duplicates, 1);
        assert!(second.log().contains("UID SEARCH UID 2:*"));
        assert!(!a.has_imap_link(&db, local));
        let link = Link::load(&db, &a, id).unwrap();
        assert_eq!(
            (link.validity, link.uid),
            if changed { (13, 42) } else { (19, 1) }
        );
        assert_eq!(link.local.read, changed);
    }
}

#[test]
fn failure_to_record_link_rolls_back_mail_and_cursor() {
    let db = profile();
    flags::init(&db).unwrap();
    db.connection().exec("CREATE TRIGGER broken BEFORE INSERT ON imap_links BEGIN SELECT RAISE(ABORT,'broken'); END",&[]).unwrap();
    let mut io = page(1..=1, |_| "Subject: Test\r\n\r\ntext".into());
    assert!(
        download(
            &mut BufReader::new(&mut io),
            &account(),
            &db,
            false,
            &Mailbox::INBOX
        )
        .is_err()
    );
    assert_eq!(db.unread().unwrap(), 0);
    let key = cursor_key(&account(), 19, &Mailbox::INBOX).unwrap();
    assert!(db.setting(&key).unwrap().is_empty());
}

#[test]
fn concurrent_checkpoint_never_rewinds_another_session() {
    let db = profile();
    let mut first = String::new();
    let mut second = String::new();
    let key = cursor_key(&account(), 19, &Mailbox::INBOX).unwrap();
    checkpoint(&db, &key, &mut first, "10:11".into()).unwrap();
    assert!(checkpoint(&db, &key, &mut second, "10:10".into()).is_err());
    assert_eq!(db.setting(&key).unwrap(), "10:11");
}

#[test]
fn resetting_an_account_never_adopts_other_accounts_or_moved_mail() {
    let db = profile();
    let mut other = account();
    other.email = "other@example.org".into();
    let foreign = receive_link(&db, &other, Mailbox::INBOX, 42);
    let unrelated = String::from_utf8(db.raw(foreign).unwrap()).unwrap();
    let owned = "Subject: Owned\r\n\r\ntext";
    let moved = "Subject: Moved\r\n\r\ntext";
    let mut original = page(
        1..=2,
        |uid| if uid == 1 { owned.into() } else { moved.into() },
    );
    sync_page(&db, &mut original);
    let local = db.received_id(moved.as_bytes(), "inbox").unwrap().unwrap();
    db.action(local, "archive").unwrap();
    let mut reset = Script::new(&format!(
        "* OK [UIDVALIDITY 20]\r\nR2 OK\r\n* SEARCH 3 4\r\nR3 OK\r\n* 1 FETCH (UID 3 FLAGS () BODY[] {{{}}}\r\n{unrelated})\r\nR4 OK\r\n* 2 FETCH (UID 4 FLAGS () BODY[] {{{}}}\r\n{moved})\r\nR5 OK\r\n",
        unrelated.len(),
        moved.len()
    ));
    assert_eq!(sync_page(&db, &mut reset).duplicates, 2);
    assert!(!account().has_imap_link(&db, foreign));
    assert_eq!(Link::load(&db, &other, foreign).unwrap().uid, 42);
    db.action(local, "restore").unwrap();
    assert_eq!(Link::load(&db, &account(), local).unwrap().validity, 19);
}

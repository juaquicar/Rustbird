use super::*;
use crate::transport::{
    reconcile::tests::{add, profile},
    tests::{FLAGS_AUTH, Script, account},
};

#[test]
fn copyuid_handles_both_response_forms_and_rejects_bad_sets() {
    let uids = [1, 3, 4];
    for prefix in ["* OK", "R5 OK"] {
        let row = format!("{prefix} [COPYUID 42 4:3,1 70:72] saved");
        let (validity, pairs) = copyuid(std::slice::from_ref(&row), 5, &uids).unwrap();
        assert_eq!(validity, 42);
        assert_eq!(pairs, BTreeMap::from([(1, 72), (3, 70), (4, 71)]));
        assert!(copyuid(&[row.clone(), row], 5, &uids).is_none());
    }
    for fields in [
        "0 1,3:4 1:3",
        "1 1,3:4 5,6,6",
        "1 1,3,3 5:7",
        "1 1,3:4 1:4294967295",
        "1 1,3:4 1:*",
        "1 1,3:4 1:2",
        "1 1:3 1:3",
        "1 1,3:4 1:3 4",
    ] {
        assert!(copyuid(&[format!("R5 OK [COPYUID {fields}]")], 5, &uids).is_none());
    }
}
const CAPS: &str = "* CAPABILITY IMAP4rev1 MOVE UIDPLUS\r\nR2 OK\r\n";
const SELECT: &str = "* OK [UIDVALIDITY 13] ok\r\nR3 OK [READ-WRITE]\r\n";

fn target(db: &Store) -> String {
    db.map_folders(&account().imap, &[("Trash".into(), "Papelera".into())])
        .unwrap();
    db.server_folders(&account().imap).unwrap().pop().unwrap().0
}

fn execute(db: &Store, plan: &Movement, reply: &str) -> (Result<String>, String) {
    let mut io = Script::new(&format!("{FLAGS_AUTH}{reply}"));
    let result = plan.execute(&mut BufReader::new(&mut io), db, &account());
    let log = io.log();
    for forbidden in ["UID COPY", "EXPUNGE", "\\Deleted", " CLOSE", "UID STORE"] {
        assert!(!log.contains(forbidden));
    }
    (result, log)
}

#[test]
fn one_uid_move_retargets_links_and_hashes_without_changing_the_downloader_cursor() {
    let db = profile();
    let dest = target(&db);
    let ids = [add(&db, 42), add(&db, 43)];
    let raw = db.raw(ids[0]).unwrap();
    db.action(ids[0], "star").unwrap();
    let key = imap::cursor_key(&account(), 99, &Mailbox::remote("Trash", &dest).unwrap()).unwrap();
    db.configure(&[(&key, "5:15")]).unwrap();
    let plan = Movement::prepare(&db, &account(), &[ids[1], ids[0]], &dest).unwrap();
    let (result, log) = execute(
        &db,
        &plan,
        &format!(
            "{CAPS}{SELECT}* SEARCH 43 42\r\nR4 OK\r\n* OK [COPYUID 99 42:43 50,57] moved\r\n* 7 EXPUNGE\r\n* 7 EXPUNGE\r\nR5 OK\r\n"
        ),
    );
    result.unwrap();
    assert!(log.ends_with(concat!(
        "R2 CAPABILITY\r\nR3 SELECT INBOX\r\nR4 UID SEARCH UID 42,43\r\n",
        "R5 UID MOVE 42,43 \"Trash\"\r\nEND LOGOUT\r\n"
    )));
    assert_eq!(db.setting(&key).unwrap(), "5:15");
    assert_eq!(db.received_id(&raw, &dest).unwrap(), Some(ids[0]));
    assert_eq!(db.received_id(&raw, "inbox").unwrap(), None);
    assert!(!db.receive_into(&raw, false, false, &dest).unwrap());
    assert_eq!(db.list(&dest, "", 0).unwrap().len(), 2);
    assert_eq!(db.list("starred", "", 0).unwrap().len(), 1);
    // The destination still needs mail from before the MOVE. Do not fetch
    // either known UID again, even if the server rewrites copied headers.
    let fresh = "Subject: Otro\r\n\r\nhola";
    let mut download = Script::new(&format!(
        "{FLAGS_AUTH}* OK [UIDVALIDITY 99] ok\r\nR2 OK\r\n* SEARCH 49 50 57\r\nR3 OK\r\n* 1 FETCH (UID 49 FLAGS () BODY[] {{{}}}\r\n{fresh})\r\nR4 OK\r\n",
        fresh.len(),
    ));
    let report = imap::sync(
        &mut BufReader::new(&mut download),
        &account(),
        &db,
        false,
        Mailbox::remote("Trash", &dest).unwrap(),
    )
    .unwrap();
    assert_eq!((report.added, report.duplicates), (1, 2));
    assert_eq!(download.log().matches("UID FETCH").count(), 1);
    assert!(download.log().contains("UID SEARCH UID 16:*"));
    assert_eq!(db.setting(&key).unwrap(), "5:57");
    for (id, new_uid) in ids.into_iter().zip([50, 57]) {
        let link = Link::load(&db, &account(), id).unwrap();
        assert_eq!((link.uid, link.validity), (new_uid, 99));
        assert_eq!(link.wire, "Trash");
        assert_eq!(link.folder, dest);
    }
    let plan = Movement::prepare(&db, &account(), &ids, "inbox").unwrap();
    let (result, log) = execute(
        &db,
        &plan,
        concat!(
            "* CAPABILITY IMAP4rev2\r\nR2 OK\r\n* OK [UIDVALIDITY 99] ok\r\nR3 OK [READ-WRITE]\r\n",
            "* ESEARCH (TAG \"R4\") UID ALL 50,57\r\nR4 OK\r\nR5 OK [COPYUID 13 50,57 99:100]\r\n"
        ),
    );
    result.unwrap();
    assert!(log.contains("UID MOVE 50,57 INBOX"));
    assert_eq!(db.received_id(&raw, "inbox").unwrap(), Some(ids[0]));
}

#[test]
fn preflight_refuses_invalid_targets_wrong_account_stale_links_and_missing_capabilities() {
    let db = profile();
    let dest = target(&db);
    let id = add(&db, 42);
    for key in ["inbox", "trash", "local-bad", "local-imap-invalid"] {
        assert!(Movement::prepare(&db, &account(), &[id], key).is_err());
    }
    for ids in [vec![], vec![id, id], vec![id, 999]] {
        assert!(Movement::prepare(&db, &account(), &ids, &dest).is_err());
    }
    let mut other = account();
    other.email = "other@example.org".into();
    assert!(Movement::prepare(&db, &other, &[id], &dest).is_err());
    let plan = Movement::prepare(&db, &account(), &[id], &dest).unwrap();
    for script in [
        "* CAPABILITY IMAP4rev1 UIDPLUS\r\nR2 OK\r\n".into(),
        "* CAPABILITY IMAP4rev1 IMAP4rev2\r\nR2 OK\r\n".into(),
        format!("{CAPS}* OK [UIDVALIDITY 14] stale\r\nR3 OK [READ-WRITE]\r\n"),
        format!("{CAPS}* OK [UIDVALIDITY 13] valid\r\nR3 OK [READ-ONLY]\r\n"),
        format!("{CAPS}{SELECT}* SEARCH\r\nR4 OK\r\n"),
        format!("{CAPS}{SELECT}* SEARCH 42\r\n* OK [UIDVALIDITY 99]\r\nR4 OK\r\n"),
    ] {
        let (result, log) = execute(&db, &plan, &script);
        assert!(result.is_err());
        assert!(!log.contains("UID MOVE"));
    }
    db.action(id, "read").unwrap();
    let (result, log) = execute(
        &db,
        &plan,
        &format!("{CAPS}{SELECT}* SEARCH 42\r\nR4 OK\r\n"),
    );
    assert!(result.is_err());
    assert!(!log.contains("UID MOVE"));
    let raw = db.raw(id).unwrap();
    assert!(db.receive_into(&raw, false, false, &dest).unwrap());
    assert!(Movement::prepare(&db, &account(), &[id], &dest).is_err());
}

#[test]
fn unconfirmed_move_is_never_retried_or_treated_as_a_success() {
    let db = profile();
    let dest = target(&db);
    let id = add(&db, 42);
    let plan = Movement::prepare(&db, &account(), &[id], &dest).unwrap();
    for tail in [
        "",
        "R5 NO [OVERQUOTA]\r\n",
        "R5 OK\r\n* SEARCH 42\r\nR6 OK\r\n",
        "R5 OK [COPYUID 44 43 51]\r\n",
        "* OK [COPYUID 1 42 51]\r\nR5 NO\r\n",
        "* OK [UIDVALIDITY 14]\r\nR5 OK [COPYUID 1 42 51]\r\n",
    ] {
        let (result, log) = execute(
            &db,
            &plan,
            &format!("{CAPS}{SELECT}* SEARCH 42\r\nR4 OK\r\n{tail}"),
        );
        assert!(result.is_err());
        assert_eq!(log.matches("UID MOVE").count(), 1);
        assert_eq!(Link::load(&db, &account(), id).unwrap().uid, 42);
        assert_eq!(db.unread().unwrap(), 1);
    }
    let (result, log) = execute(
        &db,
        &plan,
        &format!("{CAPS}{SELECT}* SEARCH 42\r\nR4 OK\r\nR5 OK\r\n* SEARCH\r\nR6 OK\r\n"),
    );
    assert!(result.unwrap().contains(RECOVERY));
    assert!(log.contains("R6 UID SEARCH UID 42"));
    assert!(!account().has_imap_link(&db, id));
    assert_eq!(
        db.list(&db.ensure_folder(RECOVERY).unwrap(), "", 0)
            .unwrap()[0]
            .id,
        id
    );
    let raw = db.raw(id).unwrap();
    assert!(db.receive_into(&raw, false, false, &dest).unwrap());
}

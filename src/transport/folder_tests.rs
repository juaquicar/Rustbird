use super::*;
use crate::transport::tests::{FLAGS_AUTH, Script, account, receive_link};
use std::path::Path;

fn profile() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}

fn original(db: &Store) -> String {
    db.map_folders(&account().imap, &[("Old".into(), "Old".into())])
        .unwrap();
    db.server_folders(&account().imap).unwrap().pop().unwrap().0
}

const DISCOVER: &str = "* LIST () \"/\" \"Old\"\r\nR2 OK\r\n";
const VALID: &str = "* OK [UIDVALIDITY 13] ok\r\nR3 OK [READ-ONLY]\r\n";

#[test]
fn create_encodes_utf7_escapes_quotes_and_maps_only_after_list_confirms() {
    let a = account();
    let db = profile();
    for invalid in [
        "",
        " INBOX",
        "inbox",
        "\r\nR3 DELETE x",
        "x\0y",
        "A//B",
        "A/../B",
        "A/",
        "/B",
        "..",
    ] {
        assert!(a.create_imap_folder(&db, invalid).is_err());
    }
    for (name, expected) in [
        ("台北", "&U,BTFw-"),
        ("日本語", "&ZeVnLIqe-"),
        ("📬", "&2D3c7A-"),
        ("Año & fotos", "A&APE-o &- fotos"),
    ] {
        assert_eq!(encode(name).unwrap(), expected);
        assert_eq!(decode(expected).unwrap(), name);
    }
    let wire = encode("Año & \"fotos\"").unwrap();
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}{DISCOVER}R3 OK\r\n* LIST (\\HasNoChildren) \"/\" \"A&APE-o &- \\\"fotos\\\"\"\r\nR4 OK\r\n"
    ));
    create(&mut BufReader::new(&mut io), &a, &db, &wire).unwrap();
    assert!(
        io.log()
            .contains("R3 CREATE \"A&APE-o &- \\\"fotos\\\"\"\r\nR4 LIST \"\" \"*\"\r\n")
    );
    let folders = db.server_folders(&a.imap).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].1, "IMAP/Año & \"fotos\"");
    assert_eq!(db.wire_name(&a.imap, &folders[0].0).unwrap().unwrap(), wire);
}

#[test]
fn failed_creation_or_unknown_result_never_claims_a_remote_folder() {
    let a = account();
    let db = profile();
    for reply in [
        "* LIST () \".\" \"Other\"\r\nR2 OK\r\n".to_string(),
        format!("{DISCOVER}R3 NO cannot create\r\n"),
        format!("{DISCOVER}R3 OK\r\nR4 OK\r\n"),
        format!("{DISCOVER}R3 OK\r\n* LIST (\\Noselect) \"/\" \"New.A\"\r\nR4 OK\r\n"),
    ] {
        let mut io = Script::new(&format!("{FLAGS_AUTH}{reply}"));
        assert!(create(&mut BufReader::new(&mut io), &a, &db, "New.A").is_err());
        assert_eq!(
            io.log().matches(" CREATE ").count(),
            usize::from(reply.contains("R3 "))
        );
        assert!(db.server_folders(&a.imap).unwrap().is_empty());
    }
}

#[test]
fn rename_preserves_cache_uid_cursor_and_settings_after_rediscovery() {
    let a = account();
    let db = profile();
    let key = original(&db);
    let old = || Mailbox::remote("Old", &key).unwrap();
    let id = receive_link(&db, &a, old(), 42);
    db.configure(&[("startup_folder", &key)]).unwrap();
    let previous = imap::cursor_key(&a, 13, &old()).unwrap();
    let next = imap::cursor_key(&a, 13, &Mailbox::remote("A&APE-o", &key).unwrap()).unwrap();
    let mut io = Script::new(&format!("{FLAGS_AUTH}{DISCOVER}{VALID}R4 OK\r\n"));
    rename(&mut BufReader::new(&mut io), &a, &db, old(), "A&APE-o").unwrap();
    assert!(
        io.log()
            .ends_with("R3 EXAMINE \"Old\"\r\nR4 RENAME \"Old\" \"A&APE-o\"\r\nEND LOGOUT\r\n")
    );
    for _ in 0..2 {
        db.map_folders(
            &a.imap,
            &[
                ("Old".into(), "Old".into()),
                ("A&APE-o".into(), "Año".into()),
            ],
        )
        .unwrap();
    }
    assert_eq!(db.setting("startup_folder").unwrap(), key);
    assert_eq!(db.setting(&previous).unwrap(), "");
    assert_eq!(db.setting(&next).unwrap(), "42:42");
    let list = db.server_folders(&a.imap).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.contains(&(key.clone(), "IMAP/Año".into())));
    assert!(list.iter().any(|(k, n)| n == "IMAP/Old" && k != &key));
    assert_eq!(db.wire_name(&a.imap, &key).unwrap().unwrap(), "A&APE-o");
    assert_eq!(
        db.received_id(&db.raw(id).unwrap(), &key).unwrap(),
        Some(id)
    );
    let link = flags::Link::load(&db, &a, id).unwrap();
    assert_eq!((link.uid, link.validity), (42, 13));
    assert_eq!(link.wire, "A&APE-o");
}

#[test]
fn rename_rejects_children_and_stale_identity_and_leaves_cache_untouched_on_failure() {
    let a = account();
    let db = profile();
    let key = original(&db);
    let old = || Mailbox::remote("Old", &key).unwrap();
    let id = receive_link(&db, &a, old(), 42);
    assert!(a.rename_imap_folder(&db, "inbox", "Other").is_err());
    assert!(a.rename_imap_folder(&db, &key, "inbox").is_err());
    for reply in [
        "* LIST (\\HasChildren) \"/\" \"Old\"\r\nR2 OK\r\n".to_string(),
        format!("* LIST (\\Noselect) \"/\" \"Old/Child\"\r\n{DISCOVER}"),
        format!("* LIST () \"/\" \"New\"\r\n{DISCOVER}"),
        format!("{DISCOVER}* OK [UIDVALIDITY 42]\r\nR3 OK\r\n"),
        format!("{DISCOVER}{VALID}R4 NO\r\n"),
    ] {
        let mut io = Script::new(&format!("{FLAGS_AUTH}{reply}"));
        assert!(rename(&mut BufReader::new(&mut io), &a, &db, old(), "New").is_err());
        assert_eq!(
            io.log().matches(" RENAME ").count(),
            usize::from(reply.contains("R4 "))
        );
        assert_eq!(db.wire_name(&a.imap, &key).unwrap().unwrap(), "Old");
        assert_eq!(flags::Link::load(&db, &a, id).unwrap().wire, "Old");
    }
}

#[test]
fn nested_creation_and_leaf_rename_follow_the_list_separator() {
    let a = account();
    let db = profile();
    let parent = "* LIST () \".\" \"A&APE-o.Trabajo\"\r\n";
    let leaf = "* LIST () \".\" \"A&APE-o.Trabajo.Fotos\"\r\n";
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}{parent}R2 OK\r\nR3 OK\r\n{leaf}R4 OK\r\n"
    ));
    let path = encode_path("Año/Trabajo/Fotos").unwrap();
    create(&mut BufReader::new(&mut io), &a, &db, &path).unwrap();
    assert!(io.log().contains("R3 CREATE \"A&APE-o.Trabajo.Fotos\""));
    let (key, name) = db.server_folders(&a.imap).unwrap().pop().unwrap();
    assert_eq!(name, "IMAP/Año/Trabajo/Fotos");
    let mut io = Script::new(&format!(
        "{FLAGS_AUTH}{parent}{leaf}R2 OK\r\n{VALID}R4 OK\r\n"
    ));
    let old = Mailbox::remote("A&APE-o.Trabajo.Fotos", &key).unwrap();
    rename(&mut BufReader::new(&mut io), &a, &db, old, "Viajes").unwrap();
    assert!(
        io.log()
            .contains("R4 RENAME \"A&APE-o.Trabajo.Fotos\" \"A&APE-o.Trabajo.Viajes\"")
    );
    assert_eq!(
        db.server_folders(&a.imap).unwrap(),
        [(key, "IMAP/Año/Trabajo/Viajes".to_owned())]
    );
}

#[test]
fn nested_create_needs_existing_unambiguous_parent_and_single_leaf() {
    let a = account();
    let db = profile();
    for listing in [
        "* LIST () NIL \"Old\"\r\n",
        "* LIST (\\Noinferiors) \"/\" \"Old\"\r\n",
        "* LIST () \".\" \"Old\"\r\n",
        "* LIST () \"/\" \"Elsewhere\"\r\n",
        "* LIST () \"/\" \"Old\"\r\n* LIST () \".\" \"Old\"\r\n",
    ] {
        let mut io = Script::new(&format!("{FLAGS_AUTH}{listing}R2 OK\r\n"));
        assert!(create(&mut BufReader::new(&mut io), &a, &db, "Old/A.B").is_err());
        assert!(!io.log().contains(" CREATE "));
    }
}

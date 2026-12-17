use rustbird::{contacts, store::Store};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

fn db() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}

// Submit one action, then close the refreshed address book.
fn submit(db: &Store, mut action: Value) -> (Value, Option<String>) {
    let mut state = Value::Null;
    let mut error = None;
    contacts::run(db, |cmd, data| {
        if cmd == "error" {
            error = Some(data["text"].as_str().unwrap().into());
            return json!({});
        }
        assert_eq!(cmd, "contacts");
        state = data;
        action.take()
    })
    .unwrap();
    (state, error)
}

#[test]
fn sender_edit_write_delete() {
    let db = db();
    assert!(contacts::suggestions(&db).unwrap().is_empty());
    let email = "ana@example.org";
    let name = "Ana D'Ávila";
    let mut first = true;
    contacts::run_for(
        &db,
        |cmd, data| {
            assert_eq!(cmd, "contacts");
            if first {
                first = false;
                assert_eq!(data["edit"], json!({"email":email, "name":name}));
                return json!({"action":"save", "contact":data["edit"]});
            }
            assert_eq!(data["rows"][0]["name"], name);
            json!({})
        },
        name,
        email,
    )
    .unwrap();
    let mut entry = Value::Null;
    contacts::run_for(
        &db,
        |_, data| {
            entry = data["rows"][0].clone();
            assert_eq!(data["selected"], entry["id"]);
            assert!(data["edit"].is_null());
            json!({})
        },
        "",
        "ANA@example.org",
    )
    .unwrap();
    let id = entry["id"].clone();
    entry["email"] = json!("ana+personal@example.org");
    entry["company"] = json!("Ejemplo");
    let (book, err) = submit(&db, json!({"action":"save","contact":entry}));
    assert!(err.is_none());
    assert_eq!(book["rows"], json!([entry]));
    assert_eq!(
        contacts::suggestions(&db).unwrap(),
        ["ana+personal@example.org"]
    );
    let to = contacts::run(&db, |_, _| json!({"action":"write","id":id})).unwrap();
    assert_eq!(to.as_deref(), Some("ana+personal@example.org"));
    let (book, err) = submit(&db, json!({"action":"delete","id":id}));
    assert!(err.is_none());
    assert_eq!(book["rows"], json!([]));
}

#[test]
fn errors_preserve_edits_and_never_replace_an_existing_contact() {
    let db = db();
    let add = |email| json!({"action":"save","contact":{"email":email,"name":"Pepe"}});
    assert!(submit(&db, add("p@example.org")).1.is_none());
    let rows = submit(&db, add("t@example.org")).0["rows"].clone();
    let mut duplicate_edit = add("P@example.org");
    duplicate_edit["contact"]["id"] = rows[1]["id"].clone();
    for attempt in [
        add("P@example.org"),
        duplicate_edit,
        add("a@example.org, b@example.org"),
        add("a@example.org\r\nCc: other@example.org"),
    ] {
        let (book, err) = submit(&db, attempt.clone());
        assert!(err.is_some());
        assert_eq!(book["edit"], attempt["contact"]);
        assert_eq!(book["rows"], rows);
    }
}

#[test]
fn vcard_import_reopen_export_and_roundtrip() {
    let root = std::env::temp_dir().join(format!("rustbird-vcard-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let input = root.join("in.vcf");
    let output = root.join("out.vcf");
    let profile = root.join("book.sqlite");
    fs::write(
        &input,
        concat!(
            "\u{feff}BEGIN:VCARD\r\nVERSION:3.0\r\nN:García;Luz;;;\r\n",
            "item1.EMAIL;TYPE=internet:luz@\r\n example.org\r\nEMAIL:l@example.org\r\n",
            "TEL;TYPE=home:tel:+34999\r\nORG:Sol\\, S.L.\\; A\r\n",
            "NOTE:Hola\\\\mundo\\nUna nota larga con eñes y más eñes, áéíóú, ",
            "mañana iremos de viaje a Andalucía.\r\nEND:VCARD\r\n",
            "begin:vcard\nFN:Otra\nemail:LUZ@example.org\nEMAIL:inválido\nend:vcard\n",
        ),
    )
    .unwrap();
    let import = |path: &Path| json!({"action":"import","path":path});
    let export = json!({"action":"export","path":output});
    let (book, err) = submit(&Store::open(&profile).unwrap(), import(&input));
    assert!(err.is_none());
    assert_eq!(book["rows"].as_array().unwrap().len(), 2);
    let row = &book["rows"][0];
    assert_eq!(row["name"], "Luz García");
    assert_eq!(row["phone"], "+34999");
    assert_eq!(row["company"], "Sol, S.L.; A");
    assert!(
        row["notes"]
            .as_str()
            .unwrap()
            .starts_with("Hola\\mundo\nUna")
    );
    let saved = Store::open(&profile).unwrap();
    assert_eq!(
        contacts::suggestions(&saved).unwrap(),
        ["l@example.org", "luz@example.org"]
    );
    assert!(submit(&saved, export.clone()).1.is_none());
    assert!(submit(&saved, export).1.is_some());
    let vcf = fs::read_to_string(&output).unwrap();
    assert!(vcf.contains("\r\n ") && vcf.lines().all(|line| line.len() <= 75));
    assert_eq!(
        fs::metadata(&output).unwrap().permissions().mode() & 0o077,
        0
    );
    let restored = db();
    let (copy, err) = submit(&restored, import(&output));
    assert!(err.is_none());
    for (from, to) in book["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(copy["rows"].as_array().unwrap())
    {
        for key in ["name", "email", "company", "phone", "notes"] {
            assert_eq!(from[key], to[key]);
        }
    }
    assert_eq!(
        contacts::suggestions(&saved).unwrap(),
        contacts::suggestions(&restored).unwrap()
    );

    // A broken final record rolls back all previous inserts in that transaction.
    fs::write(
        &input,
        "BEGIN:VCARD\nEMAIL:new@example.org\nEND:VCARD\nBEGIN:VCARD",
    )
    .unwrap();
    assert!(submit(&restored, import(&input)).1.is_some());
    assert_eq!(
        contacts::suggestions(&saved).unwrap(),
        contacts::suggestions(&restored).unwrap()
    );
    drop(saved);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn multiple_addresses_are_one_contact_and_conflicts_are_atomic() {
    let db = db();
    let principal = "first@example.org";
    let extra = "extra@example.org";
    let action = |contact: Value| json!({"action":"save","contact":contact});
    let (book, err) = submit(
        &db,
        action(json!({"name":"Ada","email":principal,"other_emails":[extra]})),
    );
    assert!(err.is_none());
    assert_eq!(book["rows"].as_array().unwrap().len(), 1);
    let id = &book["rows"][0]["id"];
    assert_eq!(book["rows"][0]["other_emails"], json!([extra]));
    assert_eq!(contacts::suggestions(&db).unwrap(), [extra, principal]);
    let to = contacts::run_for(
        &db,
        |_, data| {
            assert_eq!(&data["selected"], id);
            assert!(data["edit"].is_null());
            json!({"action":"write","id":id,"email":extra})
        },
        "",
        "EXTRA@example.org",
    )
    .unwrap();
    assert_eq!(to.as_deref(), Some(extra));
    assert!(
        contacts::run(
            &db,
            |_, _| json!({"action":"write","id":id,"email":"other@example.org"})
        )
        .is_err()
    );

    let other = "other@example.org";
    let (book, err) = submit(&db, action(json!({"email":other})));
    assert!(err.is_none());
    for candidate in [
        json!({"email":"EXTRA@example.org"}),
        json!({"email":"new@example.org","other_emails":[principal]}),
        json!({"id":id,"email":"new@example.org","other_emails":[extra,other]}),
        json!({"id":id,"email":principal,"other_emails":[extra,"EXTRA@example.org"]}),
        json!({"id":id,"email":principal,"other_emails":["not valid"]}),
    ] {
        let (after, err) = submit(&db, action(candidate));
        assert!(err.is_some());
        assert_eq!(after["rows"], book["rows"]);
    }
    let (changed, err) = submit(
        &db,
        action(json!({"id":id,"email":extra,"other_emails":[principal]})),
    );
    assert!(err.is_none());
    assert_eq!(changed["selected"], *id);
    assert!(submit(&db, json!({"action":"delete","id":id})).1.is_none());
    assert_eq!(contacts::suggestions(&db).unwrap(), [other]);
}

#[test]
fn secondary_addresses_survive_reopen_and_export_as_one_vcard() {
    let root = std::env::temp_dir().join(format!("rustbird-multi-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("profile.sqlite");
    let output = root.join("book.vcf");
    let contact = json!({"email":"a@example.org","other_emails":["z@example.org","b@example.org"]});
    let (_, err) = submit(
        &Store::open(&path).unwrap(),
        json!({"action":"save","contact":contact}),
    );
    assert!(err.is_none());
    let saved = Store::open(&path).unwrap();
    let (book, err) = submit(&saved, json!({"action":"export","path":output}));
    assert!(err.is_none());
    assert_eq!(book["rows"][0]["other_emails"], contact["other_emails"]);
    let text = fs::read_to_string(&output).unwrap();
    assert_eq!(text.matches("BEGIN:VCARD").count(), 1);
    assert!(text.contains("EMAIL:a@example.org\r\nEMAIL:z@example.org\r\nEMAIL:b@example.org\r\n"));
    let (after, err) = submit(&saved, json!({"action":"import","path":output}));
    assert!(err.is_none());
    assert_eq!(after["rows"], book["rows"]);
    drop(saved);
    fs::remove_dir_all(root).unwrap();
}

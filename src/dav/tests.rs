use super::*;
use std::path::Path;
const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:uid1\r\nFN:Ana\r\nEMAIL:ana@example.org\r\nPHOTO:cid:private\r\nEND:VCARD\r\n";
const EVENT: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:uid1\r\nDTSTAMP:20280101T150000Z\r\nSUMMARY:Ana\r\nDTSTART:20280227T090000Z\r\nDTEND:20280227T100000Z\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

struct Mock {
    body: Option<String>,
    version: usize,
    writes: usize,
    fail: bool,
    missing: bool,
}
impl Mock {
    fn with(body: &str) -> Self {
        Self {
            body: Some(body.into()),
            version: 1,
            writes: 0,
            fail: false,
            missing: false,
        }
    }
    fn client(
        &mut self,
        kind: Kind,
        store: &Store,
        operation: impl FnOnce(&Store, &mut Client<'_>) -> Result<()>,
    ) -> Result<()> {
        let mut ui = |cmd: &str, v: Value| {
            assert_eq!(cmd, "dav-request");
            assert_eq!(v["kind"], kind.name());
            let href = "https://test.invalid/book/uid1";
            let tag = format!("\"v{}\"", self.version);
            match field(&v, "method") {
                "list" => {
                    if self.body.is_some() && !self.missing {
                        json!({"entries":[{"href":href,"etag":tag}]})
                    } else {
                        json!({"entries":[]})
                    }
                }
                "get" => match &self.body {
                    Some(body) => json!({"href":href,"etag":tag,"body":body}),
                    None => json!({"error":"missing","status":404}),
                },
                method @ ("put" | "delete") => {
                    if self.fail {
                        return json!({"status":412,"error":"precondition failed"});
                    }
                    if self.body.is_none() {
                        assert_eq!(v["etag"], "")
                    } else {
                        assert_eq!(v["etag"], tag)
                    }
                    self.writes += 1;
                    self.version += 1;
                    self.body = if method == "put" {
                        Some(field(&v, "body").into())
                    } else {
                        None
                    };
                    json!({"href":href,"etag":format!("\"v{}\"",self.version)})
                }
                _ => panic!(),
            }
        };
        let mut c = Client {
            kind,
            scope: kind.name().into(),
            settings: json!({}),
            ui: &mut ui,
        };
        operation(store, &mut c)
    }
    fn sync(&mut self, db: &Store, kind: Kind, expected: Change, choice: &str) -> Result<()> {
        self.client(kind, db, |db, c| {
            let p = prepare(db, c)?;
            assert_eq!(p.edits.len(), 1);
            let e = &p.edits[0];
            assert!(e.change == expected);
            e.execute(db, c, choice)
        })
    }
}
#[test]
fn round_trip_for_each_collection_and_both_deletion_directions() -> Result<()> {
    let db = Store::open(Path::new(":memory:"))?;
    for (kind, source) in [(Kind::Contacts, CARD), (Kind::Calendar, EVENT)] {
        let mut server = Mock::with(source);
        server.sync(&db, kind, Change::NewRemote, "pull")?;
        assert_eq!(server.writes, 0);
        server.client(kind, &db, |db, c| {
            let plan = prepare(db, c)?;
            assert_eq!(plan.unchanged, 1);
            assert!(plan.edits.is_empty());
            Ok(())
        })?;
        let updated = source.replace("Ana", "Beatriz");
        kind.apply(&db, &updated, Some("uid1"))?;
        server.sync(&db, kind, Change::LocalChanged, "push")?;
        assert!(server.body.as_ref().unwrap().contains("Beatriz"));
        if kind == Kind::Contacts {
            assert!(server.body.as_ref().unwrap().contains("PHOTO:cid:private"))
        }
        server.body = Some(source.replace("Ana", "Carla"));
        server.version += 1;
        server.sync(&db, kind, Change::RemoteChanged, "pull")?;
        assert!(kind.item(&db, "uid1")?.unwrap().contains("Carla"));
        kind.remove(&db, "uid1")?;
        server.sync(&db, kind, Change::LocalGone, "remove-remote")?;
        assert!(server.body.is_none());
        kind.apply(&db, source, None)?;
        server.sync(&db, kind, Change::NewLocal, "push")?;
        server.body = None;
        server.sync(&db, kind, Change::RemoteGone, "remove-local")?;
        assert!(kind.item(&db, "uid1")?.is_none());
    }
    Ok(())
}
#[test]
fn simultaneous_edits_and_rejected_preconditions_do_not_overwrite_either_side() -> Result<()> {
    let db = Store::open(Path::new(":memory:"))?;
    let kind = Kind::Contacts;
    let mut server = Mock::with(CARD);
    server.sync(&db, kind, Change::NewRemote, "pull")?;
    server.body = Some(CARD.replace("Ana", "Remoto"));
    server.version += 1;
    kind.apply(&db, &CARD.replace("Ana", "Local"), Some("uid1"))?;
    server.sync(&db, kind, Change::Conflict, "skip")?;
    server.fail = true;
    assert!(server.sync(&db, kind, Change::Conflict, "push").is_err());
    assert_eq!(server.writes, 0);
    assert!(kind.item(&db, "uid1")?.unwrap().contains("Local"));
    server.sync(&db, kind, Change::Conflict, "pull")?;
    assert!(kind.item(&db, "uid1")?.unwrap().contains("Remoto"));
    Ok(())
}
#[test]
fn listing_omission_is_not_a_confirmed_deletion() -> Result<()> {
    let db = Store::open(Path::new(":memory:"))?;
    let mut server = Mock::with(CARD);
    server.sync(&db, Kind::Contacts, Change::NewRemote, "pull")?;
    server.missing = true;
    assert!(
        server
            .sync(&db, Kind::Contacts, Change::RemoteGone, "remove-local")
            .is_err()
    );
    assert!(Kind::Contacts.item(&db, "uid1")?.is_some());
    Ok(())
}
#[test]
fn unsupported_event_or_stale_preview_cannot_overwrite_a_local_edit() -> Result<()> {
    let db = Store::open(Path::new(":memory:"))?;
    let kind = Kind::Calendar;
    let mut server = Mock::with(EVENT);
    server.sync(&db, kind, Change::NewRemote, "pull")?;
    server.version += 1;
    server.body = Some(EVENT.replace("Ana", "Server"));
    server.client(kind, &db, |db, c| {
        let p = prepare(db, c)?;
        kind.apply(db, &EVENT.replace("Ana", "Local"), Some("uid1"))?;
        assert!(p.edits[0].execute(db, c, "pull").is_err());
        Ok(())
    })?;
    server.body = Some(EVENT.replace(
        "SUMMARY:Ana",
        "ATTENDEE:mailto:ana@example.org\r\nSUMMARY:Ana",
    ));
    server.client(kind, &db, |db, c| {
        let p = prepare(db, c)?;
        assert_eq!(p.skipped, 1);
        assert!(p.edits.is_empty());
        Ok(())
    })?;
    assert!(kind.item(&db, "uid1")?.unwrap().contains("Local"));
    Ok(())
}
#[test]
fn vault_is_scoped_to_service_user_and_collection() {
    let original = scope_of(Kind::Contacts, "https://dav.invalid/contacts/", "A");
    for other in [
        scope_of(Kind::Calendar, "https://dav.invalid/contacts/", "A"),
        scope_of(Kind::Contacts, "https://dav.invalid/contacts/", "B"),
        scope_of(Kind::Contacts, "https://dav.invalid/calendar/", "A"),
    ] {
        assert_ne!(vault_key(&original, "slot"), vault_key(&other, "slot"));
    }
}

#[test]
fn switching_providers_does_not_export_other_collections() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    for (kind, source) in [(Kind::Contacts, CARD), (Kind::Calendar, EVENT)] {
        let mut server = Mock::with(source);
        server.sync(&store, kind, Change::NewRemote, "pull")?;
        server.client(kind, &store, |store, c| {
            c.scope = "second".into();
            let p = prepare(store, c)?;
            assert_eq!(p.skipped, 1);
            assert!(p.edits.is_empty());
            Ok(())
        })?;
        server.body = None;
        server.client(kind, &store, |store, c| {
            c.scope = "second".into();
            let p = prepare(store, c)?;
            assert_eq!(p.skipped, 0);
            assert!(p.edits.is_empty());
            Ok(())
        })?;
        assert_eq!(server.writes, 0);
        assert!(kind.item(&store, "uid1")?.is_some());
    }
    Ok(())
}

#[test]
fn overlapping_addresses_are_skipped_and_previews_omit_photos() -> Result<()> {
    let db = Store::open(Path::new(":memory:"))?;
    let kind = Kind::Contacts;
    let mut server = Mock::with(CARD);
    server.sync(&db, kind, Change::NewRemote, "pull")?;
    server.body = Some(CARD.replace("uid1", "other").replace("ana@", "ANA@"));
    server.client(kind, &db, |store, c| {
        c.scope = "other".into();
        let p = prepare(store, c)?;
        assert_eq!(p.skipped, 1);
        assert!(p.edits.is_empty());
        Ok(())
    })?;
    let (title, details) = preview(Some(CARD));
    assert_eq!(title, "Ana");
    assert!(details.contains("ana@example.org"));
    assert!(!details.contains("private"));
    let (_, details) = preview(Some(EVENT));
    assert!(details.contains("20280227T090000Z"));
    Ok(())
}

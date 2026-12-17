use super::*;
use std::path::Path;
fn contact() -> Value {
    json!({"resourceName":"people/c123","etag":"v1","metadata":{"sources":[{"type":"CONTACT","id":"123","etag":"source1"}]},
        "names":[{"displayName":"María Gómez","givenName":"María","familyName":"Gómez"}],
        "phoneNumbers":[{"value":"555","type":"home"},{"value":"111","type":"cell"}],
        "emailAddresses":[{"value":"b@example.org","type":"home"},{"value":"a@example.org","metadata":{"primary":true},"type":"work"}]})
}
fn meeting() -> Value {
    json!({"id":"abc","etag":"\"v1\"","summary":"Reunión","status":"confirmed",
        "start":{"dateTime":"2028-04-04T07:00:00Z","timeZone":"Europe/Madrid"},
        "end":{"dateTime":"2028-04-04T08:00:00Z","timeZone":"Europe/Madrid"},
        "description":"Prueba\nSegunda línea","reminders":{"useDefault":true},"recurrence":["RRULE:FREQ=WEEKLY;COUNT=3"]})
}
fn ok(data: Value) -> Value {
    json!({"status":200,"data":data})
}
fn user() -> Value {
    ok(json!({"sub":"123","email":"a@example.org","email_verified":true}))
}
fn setup(cmd: &str, q: &Value) -> Value {
    match cmd {
        "google-settings" => json!({"client_id":"test-id","client_secret":"demo-only"}),
        "oauth" => {
            assert!(matches!(
                field(q, "provider"),
                "google-contacts" | "google-calendar"
            ));
            json!({"access":"access-test","refresh":"secret-test"})
        }
        "dav-review" => {
            assert!(!q.to_string().contains("access-test"));
            let actions = q["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    let options = r["options"].as_array().unwrap();
                    if options[0] == "pull" {
                        "pull"
                    } else if options.contains(&json!("push")) {
                        "push"
                    } else {
                        "skip"
                    }
                })
                .collect::<Vec<_>>();
            json!({"actions":actions})
        }
        "dav-result" => {
            assert_eq!(q["errors"], json!([]));
            Value::Null
        }
        _ => panic!("Unexpected {cmd}"),
    }
}
#[test]
fn people_uses_pagination_contact_source_and_narrow_patch() -> Result<()> {
    fn ui(cmd: &str, q: Value) -> Value {
        if cmd != "google-request" {
            return setup(cmd, &q);
        }
        assert_eq!(q["token"], "access-test");
        let url = field(&q, "url");
        if url == IDENTITY {
            return user();
        }
        if url.starts_with(&format!("{PEOPLE}/people/me/connections?")) {
            assert!(url.contains("sources=READ_SOURCE_TYPE_CONTACT"));
            if url.ends_with("&pageToken=next%2B%26%2F") {
                return ok(json!({"connections":[contact()]}));
            }
            return ok(json!({"connections":[],"nextPageToken":"next+&/"}));
        }
        assert_eq!(q["method"], "PATCH");
        assert_eq!(
            url,
            format!("{PEOPLE}/people/c123:updateContact?updatePersonFields=phoneNumbers&{FIELDS}")
        );
        let body = &q["body"];
        assert_eq!(body["metadata"]["sources"][0]["etag"], "source1");
        assert_eq!(
            body["phoneNumbers"][0],
            json!({"value":"999","type":"home"})
        );
        assert_eq!(body["phoneNumbers"][1]["value"], "111");
        assert!(body.get("names").is_none());
        ok(json!({"resourceName":"people/c123","etag":"v2"}))
    }
    let store = Store::open(Path::new(":memory:"))?;
    run(&store, false, ui)?;
    assert_eq!(
        crate::contacts::suggestions(&store)?,
        ["a@example.org", "b@example.org"]
    );
    let (uid, card) = carddav::dav_entries(&store)?.remove(0);
    assert!(card.contains("FN:María Gómez"));
    carddav::dav_put(&store, &card.replace("TEL:555", "TEL:999"), Some(&uid))?;
    run(&store, false, ui)?;
    let tags = store
        .connection()
        .query("SELECT href,etag FROM dav_links", &[], |r| {
            (r.text(0), r.text(1))
        })?;
    assert_eq!(tags, [("c123".into(), "v2".into())]);
    for value in store
        .connection()
        .query("SELECT value FROM settings", &[], |r| r.text(0))?
    {
        assert!(
            !value.contains("access-test")
                && !value.contains("secret-test")
                && !value.contains("demo-only")
        );
    }
    Ok(())
}
#[test]
fn create_contact_binds_server_id_without_changing_uid() -> Result<()> {
    fn ui(cmd: &str, q: Value) -> Value {
        if cmd != "google-request" {
            return setup(cmd, &q);
        }
        let url = field(&q, "url");
        if url == IDENTITY {
            return user();
        }
        if q["method"] == "GET" {
            return ok(json!({"totalPeople":0}));
        }
        assert_eq!(q["method"], "POST");
        assert_eq!(url, format!("{PEOPLE}/people:createContact?{FIELDS}"));
        assert_eq!(q["body"]["emailAddresses"][0]["value"], "a@example.org");
        ok(contact())
    }
    let store = Store::open(Path::new(":memory:"))?;
    carddav::dav_entries(&store)?;
    carddav::dav_put(&store, &person::card(&contact(), "local")?, None)?;
    run(&store, false, ui)?;
    let links = store
        .connection()
        .query("SELECT href,uid FROM dav_links", &[], |r| {
            (r.text(0), r.text(1))
        })?;
    assert_eq!(links, [("c123".into(), "local".into())]);
    Ok(())
}
#[test]
fn calendar_round_trip_selects_target_and_checks_versions() -> Result<()> {
    fn ui(cmd: &str, q: Value) -> Value {
        if cmd == "google-calendars" {
            assert_eq!(q["calendars"][0]["name"], "Personal");
            return json!({"id":"team+a@example.org"});
        }
        if cmd != "google-request" {
            return setup(cmd, &q);
        }
        let url = field(&q, "url");
        if url == IDENTITY {
            return user();
        }
        if url.contains("/users/me/calendarList?") {
            return ok(
                json!({"items":[{"id":"team+a@example.org","summary":"Equipo","accessRole":"writer"},
                {"id":"p","summary":"Personal","primary":true,"accessRole":"owner"}]}),
            );
        }
        assert!(url.starts_with(&format!(
            "{CALENDAR}/calendars/team%2Ba%40example%2Eorg/events"
        )));
        if q["method"] == "GET" {
            return ok(json!({"items":[meeting()]}));
        }
        assert_eq!(q["method"], "PATCH");
        assert!(url.ends_with("/events/abc"));
        assert_eq!(q["etag"], "\"v1\"");
        let data = &q["body"];
        assert_eq!(data["summary"], "Nueva reunión");
        assert_eq!(data["start"]["dateTime"], "2028-04-04T09:00:00+02:00");
        assert_eq!(data["start"]["timeZone"], "Europe/Madrid");
        assert_eq!(data["description"], "Prueba\nSegunda línea");
        assert!(data.get("reminders").is_none());
        ok(json!({"id":"abc","etag":"\"v2\""}))
    }
    let store = Store::open(Path::new(":memory:"))?;
    run(&store, true, ui)?;
    let (uid, body) = agenda::dav_entries(&store)?.remove(0);
    assert!(body.contains("DTSTART;TZID=Europe/Madrid:20280404T090000"));
    agenda::dav_put(
        &store,
        &body.replace("Reunión", "Nueva reunión"),
        Some(&uid),
    )?;
    run(&store, true, ui)?;
    let tags = store
        .connection()
        .query("SELECT etag FROM dav_links", &[], |r| r.text(0))?;
    assert_eq!(tags, ["\"v2\""]);
    Ok(())
}
#[test]
fn repeated_page_token_and_invalid_account_abort_before_review() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    assert!(
        run(&store, false, |cmd, q| {
            if cmd != "google-request" {
                return setup(cmd, &q);
            }
            if q["url"] == IDENTITY {
                user()
            } else {
                ok(json!({"connections":[contact()],"nextPageToken":"loop"}))
            }
        })
        .is_err()
    );
    assert!(crate::contacts::suggestions(&store)?.is_empty());
    assert!(
        run(&store, true, |cmd, q| {
            if cmd != "google-request" {
                return setup(cmd, &q);
            }
            assert_eq!(q["url"], IDENTITY);
            ok(json!({"sub":"x","email":"a@example.org","email_verified":false}))
        })
        .is_err()
    );
    Ok(())
}
#[test]
fn readonly_and_missing_people_delete_preconditions_prevent_remote_writes() {
    let mut interact = |_: &str, _: Value| panic!("Network call");
    let mut client = Client {
        kind: Kind::Calendar,
        scope: "x".into(),
        settings: json!({"google":true,"readonly":true}),
        ui: &mut interact,
    };
    let mut edit = Edit {
        change: Change::LocalGone,
        uid: "x".into(),
        href: "abc".into(),
        tag: "v".into(),
        local: None,
        remote: None,
        previous: None,
    };
    assert!(!edit.actions(&client).contains(&"remove-remote"));
    client.settings["readonly"] = json!(false);
    assert!(edit.actions(&client).contains(&"remove-remote"));
    client.kind = Kind::Contacts;
    assert!(!edit.actions(&client).contains(&"remove-remote"));
    edit.change = Change::RemoteGone;
    assert!(!edit.actions(&client).contains(&"push"));
}
#[test]
fn reject_unsupported_series_and_ambiguous_wall_times() -> Result<()> {
    let mut item = meeting();
    item["excluded"] = json!(true);
    assert!(event::ics(&item, "uid").is_err());
    item["excluded"] = json!(false);
    item["start"]["dateTime"] = json!("2028-10-29T01:30:00Z");
    assert!(event::ics(&item, "uid").is_err());
    let day = json!({"start":{"date":"2028-02-29"},"end":{"date":"2028-03-01"},"summary":"Día","status":"confirmed"});
    assert_eq!(agenda::dav_uid(&event::ics(&day, "feb")?)?, "feb");
    Ok(())
}

#[test]
fn phone_only_contacts_are_not_suggested_as_recipients() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    carddav::dav_entries(&store)?;
    let mut person = contact();
    person.as_object_mut().unwrap().remove("emailAddresses");
    for id in ["first", "second"] {
        let body = person::card(&person, id)?;
        carddav::dav_put(&store, &body, None)?;
    }
    assert_eq!(carddav::dav_entries(&store)?.len(), 2);
    assert!(crate::contacts::suggestions(&store)?.is_empty());
    let local = carddav::dav_item(&store, "first")?.unwrap();
    let added = local.replace("TEL:555", "EMAIL:test@example.org\r\nTEL:555");
    assert_eq!(
        carddav::dav_emails(&carddav::overlay(&local, &added)?)?,
        ["test@example.org"]
    );
    assert!(carddav::dav_emails(&carddav::overlay(&added, &local)?)?.is_empty());
    carddav::dav_put(&store, &added, Some("first"))?;
    assert_eq!(crate::contacts::suggestions(&store)?, ["test@example.org"]);
    Ok(())
}

#[test]
fn calendar_creation_and_deletion_use_scoped_ids_and_preconditions() -> Result<()> {
    fn fixture(cmd: &str, q: Value) -> Value {
        assert_eq!(cmd, "google-request");
        let base = format!("{CALENDAR}/calendars/agenda/events");
        match field(&q, "method") {
            "POST" => {
                assert_eq!(q["url"], base);
                assert_eq!(q["body"]["id"], hash("new.ics"));
                assert_eq!(q["body"]["start"]["date"], "2028-02-29");
                ok(json!({"id":q["body"]["id"],"etag":"\"created\""}))
            }
            "DELETE" => {
                assert_eq!(q["url"], format!("{base}/abc"));
                assert_eq!(q["etag"], "\"v1\"");
                json!({"status":204,"data":{}})
            }
            "PATCH" => json!({"status":412,"data":{"error":"do not display"}}),
            _ => panic!("Unexpected Google fixture request"),
        }
    }
    let api = Api {
        ui: fixture,
        token: "fixture".into(),
    };
    let c = Collection {
        kind: Kind::Calendar,
        id: "agenda".into(),
        title: "Calendario".into(),
        readonly: false,
        rows: BTreeMap::from([("abc".into(), meeting())]),
    };
    let bridge = Bridge {
        api: &api,
        collection: c,
        known: BTreeMap::new(),
        scope: "scope".into(),
    };
    let day = json!({"start":{"date":"2028-02-29"},"end":{"date":"2028-03-01"},"summary":"Día","status":"confirmed"});
    let body = event::ics(&day, "local")?;
    let created = bridge.serve(json!({"method":"put","href":"new.ics","etag":"","body":body}))?;
    assert_eq!(created["href"], hash("new.ics"));
    assert_eq!(created["etag"], "\"created\"");
    let changed = bridge
        .serve(json!({"method":"put","href":"abc","etag":"\"v1\"","body":body}))
        .unwrap_err();
    assert!(!changed.to_string().contains("do not display"));
    assert!(
        bridge
            .serve(json!({"method":"delete","href":"abc","etag":"\"other\""}))
            .is_err()
    );
    bridge.serve(json!({"method":"delete","href":"abc","etag":"\"v1\""}))?;
    Ok(())
}

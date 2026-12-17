//! Exercise the real keyring and Qt HTTPS transport. Only the user's choices
//! in the settings and review dialogs are scripted.
use super::*;
use rustbird::dav;

fn scripted(cmd: &str, data: Value) -> Value {
    match cmd {
        "dav-settings" => {
            let kind = text(&data, "kind");
            let port = std::env::var("RUSTBIRD_DAV_PORT")
                .unwrap()
                .parse::<u16>()
                .unwrap();
            let real = std::env::var_os("RUSTBIRD_RADICALE").is_some();
            let user = if real { kind } else { "test" };
            let folder = if real { "book/" } else { "" };
            let url = format!("https://127.0.0.1:{port}/{kind}/{folder}");
            let password = if data["remember"] == true {
                assert_eq!(data["url"], url);
                String::new()
            } else {
                format!("local-{kind}")
            };
            json!({"url":url,"user":user,"password":password,"remember":true})
        }
        "dav-review" => {
            let actions = data["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    let options = row["options"].as_array().unwrap();
                    if options[0] == "pull" {
                        "pull"
                    } else if options.contains(&json!("remove-remote")) {
                        "remove-remote"
                    } else {
                        "push"
                    }
                })
                .collect::<Vec<_>>();
            json!({"actions":actions})
        }
        "dav-result" => {
            assert_eq!(data["errors"], json!([]));
            assert_eq!(data["pending"], 0);
            assert_eq!(data["unsupported"], 0);
            Value::Null
        }
        "dav-request" | "keyring" => ui(cmd, data),
        _ => panic!("unexpected dialog {cmd}"),
    }
}

fn round_trip() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    dav::run(&store, false, scripted)?;
    assert_eq!(contacts::suggestions(&store)?, ["ana@example.org"]);
    dav::run(&store, false, scripted)?;
    let mut edited = false;
    contacts::run(&store, |_, data| {
        if edited {
            return Value::Null;
        }
        edited = true;
        let mut contact = data["rows"][0].clone();
        contact["name"] = json!("María");
        json!({"action":"save","contact":contact})
    })?;
    dav::run(&store, false, scripted)?;
    let event = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:local\r\nDTSTAMP:20280101T120000Z\r\nDTSTART:20280227T090000Z\r\nDTEND:20280227T100000Z\r\nSUMMARY:Inicio\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    agenda::dav_put(&store, event, None)?;
    dav::run(&store, true, scripted)?;
    assert_eq!(agenda::dav_entries(&store)?.len(), 2);
    agenda::dav_put(&store, &event.replace("Inicio", "Reunión"), Some("local"))?;
    dav::run(&store, true, scripted)?;
    agenda::dav_remove(&store, "local")?;
    dav::run(&store, true, scripted)?;
    dav::run(&store, true, scripted)?;
    let entries = agenda::dav_entries(&store)?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "remote");
    Ok(())
}

#[test]
#[ignore = "scripts/test-keyring.sh starts a temporary secret service and HTTPS server"]
fn isolated_dav() -> Result<()> {
    assert_eq!(std::env::var("RUSTBIRD_TEST_VAULT")?, "isolated");
    ui(
        "init",
        json!({"style":include_str!("../ui/style.qss"),"logo":include_str!("../ui/rustbird.svg"),"folders":FOLDERS,"tags":TAGS}),
    );
    unsafe extern "C" {
        fn rustbird_test_dav_trust(file: *const c_char) -> bool;
    }
    let file = CString::new(std::env::var("SSL_CERT_FILE")?)?;
    // The test certificate is trusted only in this short-lived process.
    assert!(unsafe { rustbird_test_dav_trust(file.as_ptr()) });
    let result = round_trip().and_then(|_| google_keyring(&Store::open(Path::new(":memory:"))?));
    ui("quit", json!({}));
    result
}

// Fake the remote grant and profile endpoints. Exercise real Secret Service
// storage, service isolation, renewal, rotation and local disconnect.
fn google_keyring(store: &Store) -> Result<()> {
    for calendar in [false, true] {
        for expected in [None, Some("refresh1"), Some("refresh2")] {
            NEXT.with(|slot| slot.set(expected));
            dav::google::run(store, calendar, google_fixture)?;
        }
    }
    for calendar in [false, true] {
        dav::google::run(store, calendar, |cmd, v| match cmd {
            "google-settings" => {
                assert_eq!(v["saved"], true);
                json!({"forget":true})
            }
            "keyring" => ui(cmd, v),
            _ => panic!("Disconnect made an unexpected request"),
        })?;
    }
    for key in ["google-calendar-slot", "google-contacts-slot"] {
        assert!(store.setting(key)?.is_empty());
    }
    Ok(())
}
thread_local! {
    static NEXT:std::cell::Cell<Option<&'static str>>=const{std::cell::Cell::new(None)};
}
fn google_fixture(cmd: &str, q: Value) -> Value {
    let expected = NEXT.with(|cell| cell.get());
    match cmd {
        "google-settings" => {
            assert_eq!(q["saved"], expected.is_some());
            json!({"client_id":"test-app","client_secret":if expected.is_some(){""}else{"local-only"},"remember":true,"reuse":expected.is_some()})
        }
        "oauth" => {
            assert_eq!(q["client_secret"], "local-only");
            assert_eq!(q["refresh"].as_str(), expected);
            json!({"access":"preview","refresh":if expected.is_some(){"refresh2"}else{"refresh1"}})
        }
        "keyring" => ui(cmd, q),
        "google-request" => {
            let url = text(&q, "url");
            assert_eq!(q["method"], "GET");
            let result = if url.contains("userinfo") {
                json!({"sub":"preview","email":"a@example.org","email_verified":true})
            } else if url.contains("calendarList") {
                json!({"items":[{"id":"primary","accessRole":"reader"}]})
            } else if url.contains("connections") {
                json!({"connections":[]})
            } else {
                json!({"items":[]})
            };
            json!({"status":200,"data":result})
        }
        "google-calendars" => json!({"id":"primary"}),
        "dav-result" => {
            assert_eq!(q["errors"], json!([]));
            Value::Null
        }
        _ => panic!("Unexpected Google fixture command {cmd}"),
    }
}

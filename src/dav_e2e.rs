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
            let url = format!("https://127.0.0.1:{port}/{kind}/");
            let password = if data["remember"] == true {
                assert_eq!(data["url"], url);
                String::new()
            } else {
                format!("local-{kind}")
            };
            json!({"url":url,"user":"test","password":password,"remember":true})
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
    let result = round_trip();
    ui("quit", json!({}));
    result
}

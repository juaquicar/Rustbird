use rustbird::{Result, agenda, backup, contacts, profiles::Profiles, transport::Account};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

struct Temporary(PathBuf);
impl Temporary {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "backup-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn copies_open_mailboxes_and_preserves_every_account_without_reusing_secrets() -> Result<()> {
    let work = Temporary::new()?;
    let root = work.0.join("mail.sqlite3");
    let profiles = Profiles::open(&root)?;
    let id = profiles.add(&Account {
        email: "second@example.org".into(),
        imap: "imap.example.org".into(),
        smtp: "smtp.example.org".into(),
        oauth: false,
        password: String::new(),
    })?;
    let (_, first) = profiles.select(0)?;
    first.save(b"Subject: Inbox\n\nPrivate", "inbox", None)?;
    let (_, second) = profiles.select(id)?;
    let draft = second.save(b"Subject: Draft\n\nTest", "drafts", None)?;
    second.configure(&[
        ("secret_slot", "not-a-real-secret"),
        ("google-contacts-slot", "slot"),
        ("dav_calendar_slot", "slot"),
        ("parallel", "1"),
        ("signature", "Firma"),
    ])?;
    agenda::dav_put(
        &second,
        "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:day\nDTSTART;VALUE=DATE:20280428\nDTEND;VALUE=DATE:20280429\nSUMMARY:Vacaciones\nEND:VEVENT\nEND:VCALENDAR\n",
        None,
    )?;
    let mut created = false;
    contacts::run(&second, |_, _| {
        if created {
            return serde_json::Value::Null;
        }
        created = true;
        serde_json::json!({"action":"save","contact":{"email":"a@example.org","other_emails":["b@example.org"]}})
    })?;
    let copy = work.0.join("snapshot");
    assert_eq!(backup::create(&root, &copy)?, 2);
    assert_eq!(backup::verify(&copy)?, 2);
    assert!(backup::create(&root, &copy).is_err());
    assert_eq!(fs::metadata(&copy)?.permissions().mode() & 0o777, 0o700);
    assert_eq!(
        fs::metadata(copy.join("mail.sqlite3"))?
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let restored = work.0.join("restored");
    assert_eq!(backup::restore(&copy, &restored)?, 2);
    assert!(backup::restore(&copy, &restored).is_err());
    let recovered = Profiles::open(&restored.join("mail.sqlite3"))?;
    assert_eq!(recovered.active()?, id);
    let (_, account) = recovered.open_mailbox(id)?;
    assert_eq!(account.get(draft)?.subject, "Draft");
    assert_eq!(account.setting("signature")?, "Firma");
    assert_eq!(second.setting("secret_slot")?, "not-a-real-secret");
    for key in [
        "secret_slot",
        "dav_calendar_slot",
        "google-contacts-slot",
        "parallel",
    ] {
        assert_eq!(account.setting(key)?, "");
    }
    assert_eq!(
        agenda::dav_entries(&account)?,
        agenda::dav_entries(&second)?
    );
    assert_eq!(
        contacts::suggestions(&account)?,
        ["a@example.org", "b@example.org"]
    );
    assert_eq!(
        recovered
            .open_mailbox(0)?
            .1
            .list("inbox", "private", 0)?
            .len(),
        1
    );
    Ok(())
}
#[test]
fn corrupt_or_symlinked_contents_cannot_replace_the_destination() -> Result<()> {
    let work = Temporary::new()?;
    let root = work.0.join("mail.sqlite3");
    Profiles::open(&root)?;
    let copy = work.0.join("snapshot");
    backup::create(&root, &copy)?;
    let file = copy.join("mail.sqlite3");
    let dest = work.0.join("restored");
    fs::write(&file, b"broken")?;
    assert!(backup::verify(&copy).is_err());
    assert!(backup::restore(&copy, &dest).is_err());
    assert!(!dest.exists());
    fs::remove_file(&file)?;
    symlink(&root, &file)?;
    assert!(backup::verify(&copy).is_err());
    assert!(backup::restore(&copy, &dest).is_err());
    assert!(!dest.exists());
    Ok(())
}
#[test]
fn restores_from_cli_only_in_a_fresh_data_directory() -> Result<()> {
    let work = Temporary::new()?;
    let copy = work.0.join("backup");
    let run = |dir: &str, cmd: &str, arg: &Path| {
        Command::new(env!("CARGO_BIN_EXE_rustbird"))
            .env("XDG_DATA_HOME", work.0.join(dir))
            .args([cmd])
            .arg(arg)
            .output()
    };
    assert!(
        run("before", "--import", Path::new("samples/demo.mbox"))?
            .status
            .success()
    );
    assert!(run("before", "--backup", &copy)?.status.success());
    assert!(run("after", "--verify-backup", &copy)?.status.success());
    assert!(run("after", "--restore-backup", &copy)?.status.success());
    assert!(!run("before", "--restore-backup", &copy)?.status.success());
    let a = run("before", "--search", Path::new("de:clara"))?;
    let b = run("after", "--search", Path::new("de:clara"))?;
    assert!(a.status.success() && b.status.success() && !a.stdout.is_empty());
    assert_eq!(a.stdout, b.stdout);
    Ok(())
}

//! SQLite snapshots per account, including committed WAL pages. A manifest is
//! written last. Restore publishes a verified directory without replacing data.
use crate::{
    Result,
    profiles::Profiles,
    sqlite::{Db, Value::Text},
};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const INDEX: &str = "rustbird-backup.json";
const INVALID: &str = "La copia de Rustbird está incompleta o dañada.";
fn file_name(id: i64) -> Result<String> {
    match id {
        0 => Ok("mail.sqlite3".into()),
        n if n > 0 => Ok(format!("account-{n}.sqlite3")),
        _ => Err(INVALID.into()),
    }
}
fn new_file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}
fn input(path: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(INVALID.into());
    }
    Ok(f)
}
fn digest(path: &Path) -> Result<String> {
    Ok(blake3::Hasher::new()
        .update_reader(input(path)?)?
        .finalize()
        .to_hex()
        .to_string())
}
fn check_db(db: &Db) -> Result<()> {
    if db.query("PRAGMA integrity_check", &[], |r| r.text(0))? != ["ok"]
        || !db
            .query("PRAGMA foreign_key_check", &[], |_| ())?
            .is_empty()
    {
        return Err(INVALID.into());
    }
    Ok(())
}
fn staged(dest: &Path, build: impl FnOnce(&Path) -> Result<usize>) -> Result<usize> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if dest.try_exists()? {
        return Err("La carpeta de destino ya existe. Elige un nombre nuevo.".into());
    }
    let stamp = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    let work = parent.join(format!(".rustbird-{}-{stamp}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&work)?;
    let result = (|| -> Result<usize> {
        let count = build(&work)?;
        File::open(&work)?.sync_all()?;
        let source = CString::new(work.as_os_str().as_bytes())?;
        let target = CString::new(dest.as_os_str().as_bytes())?;
        // SAFETY: the two C strings remain alive until renameat2 returns.
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                target.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        File::open(parent)?.sync_all()?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    result
}
pub fn create(root: &Path, dest: &Path) -> Result<usize> {
    if !root.is_file() {
        return Err("No se encontró el perfil de Rustbird.".into());
    }
    let profiles = Profiles::open(root)?;
    staged(dest, |dir| {
        let mut files = Vec::new();
        let accounts = profiles.list()?;
        for (id, _) in &accounts {
            let (_, store) = profiles.open_mailbox(*id)?;
            let file = dir.join(file_name(*id)?);
            let handle = new_file(&file)?;
            store.connection().exec(
                "VACUUM INTO ?",
                &[Text(file.to_str().ok_or("Ruta no válida")?)],
            )?;
            {
                let snapshot = Db::open(&file)?;
                snapshot.exec("PRAGMA journal_mode=DELETE", &[])?;
                snapshot.exec("PRAGMA secure_delete=ON", &[])?;
                // A restored copy must not reconnect through the original keyring.
                snapshot.exec("DELETE FROM settings WHERE key IN
                 ('secret_slot','parallel','idle','interval','dav_contacts_slot','dav_calendar_slot',
                  'google-calendar-slot','google-contacts-slot')",&[])?;
                check_db(&snapshot)?;
            }
            handle.sync_all()?;
            files.push(json!({"account":id,"blake3":digest(&file)?}));
        }
        if accounts != profiles.list()? {
            return Err("Las cuentas cambiaron durante la copia. Repite la operación.".into());
        }
        let mut manifest = new_file(&dir.join(INDEX))?;
        manifest.write_all(&serde_json::to_vec_pretty(
            &json!({"format":1,"mailboxes":files}),
        )?)?;
        manifest.sync_all()?;
        Ok(files.len())
    })
}

fn contents(source: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut data = Vec::new();
    input(&source.join(INDEX))?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() > 1024 * 1024 {
        return Err(INVALID.into());
    }
    let manifest: Value = serde_json::from_slice(&data)?;
    let rows = manifest["mailboxes"].as_array().ok_or(INVALID)?;
    if manifest["format"] != 1 || rows.first().is_none_or(|r| r["account"] != 0) {
        return Err(INVALID.into());
    }
    let mut last = -1;
    let mut files = Vec::new();
    for row in rows {
        let id = row["account"].as_i64().ok_or(INVALID)?;
        let hash = row["blake3"].as_str().ok_or(INVALID)?;
        if id <= last || hash.len() != 64 {
            return Err(INVALID.into());
        }
        last = id;
        files.push((PathBuf::from(file_name(id)?), hash.to_owned()));
    }
    Ok(files)
}
pub fn verify(source: &Path) -> Result<usize> {
    let files = contents(source)?;
    for (name, expected) in &files {
        if digest(&source.join(name))? != *expected {
            return Err(INVALID.into());
        }
    }
    Ok(files.len())
}
pub fn restore(source: &Path, dest: &Path) -> Result<usize> {
    let files = contents(source)?;
    staged(dest, |dir| {
        for (name, expected) in &files {
            let path = dir.join(name);
            let mut handle = new_file(&path)?;
            std::io::copy(&mut input(&source.join(name))?, &mut handle)?;
            handle.sync_all()?;
            if digest(&path)? != *expected {
                return Err(INVALID.into());
            }
            check_db(&Db::open(&path)?)?;
        }
        let catalog = Db::open(&dir.join("mail.sqlite3"))?;
        let ids = catalog.query("SELECT id FROM profiles ORDER BY id", &[], |r| r.int(0))?;
        if ids.len() + 1 != files.len() {
            return Err(INVALID.into());
        }
        for (id, (name, _)) in ids.iter().zip(&files[1..]) {
            if Path::new(&file_name(*id)?) != name {
                return Err(INVALID.into());
            }
        }
        Ok(files.len())
    })
}

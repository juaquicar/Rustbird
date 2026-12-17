//! One isolated SQLite mailbox per account. The initial local mailbox keeps
//! its path across upgrades. Filenames are derived from numeric IDs only.
use crate::{
    Result,
    sqlite::Value::{Int, Text},
    store::Store,
    transport::Account,
};
use std::path::{Path, PathBuf};

pub struct Profiles {
    root: PathBuf,
    catalog: Store,
}

impl Profiles {
    pub fn open(path: &Path) -> Result<Self> {
        let catalog = Store::open(path)?;
        catalog.connection().exec("CREATE TABLE IF NOT EXISTS profiles (id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL COLLATE NOCASE UNIQUE)",&[])?;
        Ok(Self {
            root: path.into(),
            catalog,
        })
    }
    pub fn list(&self) -> Result<Vec<(i64, String)>> {
        let mut list = vec![(0, self.catalog.setting("email")?)];
        list.extend(self.catalog.connection().query(
            "SELECT id,email FROM profiles ORDER BY id",
            &[],
            |row| (row.int(0), row.text(1)),
        )?);
        Ok(list)
    }
    pub fn active(&self) -> Result<i64> {
        Ok(self.catalog.setting("active_profile")?.parse().unwrap_or(0))
    }
    pub fn open_mailbox(&self, id: i64) -> Result<(PathBuf, Store)> {
        let path = if id == 0 {
            self.root.clone()
        } else {
            if !self.list()?.iter().any(|(i, _)| *i == id) {
                return Err("Cuenta desconocida".into());
            }
            let file = self.file(id);
            if !file.is_file() {
                return Err("No se encuentra el buzón de la cuenta".into());
            }
            file
        };
        let db = Store::open(&path)?;
        Ok((path, db))
    }
    pub fn select(&self, id: i64) -> Result<(PathBuf, Store)> {
        let (path, db) = self.open_mailbox(id)?;
        if id != self.active()? {
            self.catalog
                .configure(&[("active_profile", &id.to_string())])?;
        }
        Ok((path, db))
    }
    fn file(&self, id: i64) -> PathBuf {
        self.root.with_file_name(format!("account-{id}.sqlite3"))
    }
    pub fn add(&self, a: &Account) -> Result<i64> {
        if self.root == Path::new(":memory:") {
            return Err("Perfil temporal".into());
        }
        if self
            .list()?
            .iter()
            .any(|(_, mail)| mail.eq_ignore_ascii_case(&a.email))
        {
            return Err("Ya hay un buzón para esta dirección".into());
        }
        let db = self.catalog.connection();
        db.write(|| {
            db.exec("INSERT INTO profiles(email) VALUES(?)", &[Text(&a.email)])?;
            let id = db.last_id();
            let path = self.file(id);
            // Never adopt or overwrite an orphaned mailbox, even after a crash.
            std::fs::File::create_new(&path)?;
            if let Err(e) = Store::open(&path).and_then(|store| a.save(&store)) {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
            Ok(id)
        })
    }
    pub fn save(&self, id: i64, db: &Store, a: &Account) -> Result<()> {
        let old = db.setting("email")?;
        if !old.is_empty() && !old.eq_ignore_ascii_case(&a.email) {
            return Err(
                "Para otra dirección usa «Añadir cuenta». Cada cuenta conserva su propio buzón."
                    .into(),
            );
        }
        if self
            .list()?
            .iter()
            .any(|(i, mail)| *i != id && mail.eq_ignore_ascii_case(&a.email))
        {
            return Err("Ya hay un buzón para esta dirección".into());
        }
        a.save(db)?;
        if id != 0 {
            self.catalog.connection().exec(
                "UPDATE profiles SET email=? WHERE id=?",
                &[Text(&a.email), Int(id)],
            )?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_preserves_local_data_and_separates_accounts() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rb-profiles-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let root = dir.join("mail.sqlite3");
        {
            let profiles = Profiles::open(&root)?;
            let (_, local) = profiles.select(0)?;
            local.save(b"Subject: original\n\nbody", "inbox", None)?;
            let mut cfg = Account {
                email: "a@example.org".into(),
                imap: "imap.example.org".into(),
                smtp: "smtp.example.org".into(),
                password: "secret".into(),
                oauth: false,
            };
            profiles.save(0, &local, &cfg)?;
            assert!(profiles.add(&cfg).is_err());
            cfg.email = "b@example.org".into();
            assert!(profiles.save(0, &local, &cfg).is_err());
            let id = profiles.add(&cfg)?;
            let (_, second) = profiles.select(id)?;
            assert_eq!(second.unread()?, 0);
            assert_eq!(Account::load(&second)?.password, "");
            assert_eq!(Profiles::open(&root)?.active()?, id);
            assert_eq!(profiles.select(0)?.1.unread()?, 1);
            assert!(profiles.select(999).is_err());
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}

//! Keep a durable copy before SMTP DATA. An interrupted attempt stays in
//! "sending" until explicitly reconciled. It must never be retried on startup.
use crate::{
    Result,
    sqlite::Value::{Int, Text},
    store::Store,
};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub struct Delivery(File);
impl Delivery {
    pub fn lock(mailbox: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(mailbox.with_extension("delivery.lock"))?;
        file.try_lock()
            .map_err(|_| "Hay un envío en curso en otra ventana. Espera a que termine.")?;
        Ok(Self(file))
    }
    fn transition(&self, db: &Store, id: i64, from: &str, to: &str) -> Result<()> {
        if db.connection().exec(
            "UPDATE mail SET folder=?,previous=NULL WHERE id=? AND folder=?",
            &[Text(to), Int(id), Text(from)],
        )? != 1
        {
            return Err(
                "El correo ha cambiado en otra ventana. Comprueba su estado antes de continuar."
                    .into(),
            );
        }
        Ok(())
    }
    pub fn start(&self, db: &Store, id: i64) -> Result<()> {
        self.transition(db, id, "drafts", "sending")
    }
    pub fn resolve(&self, db: &Store, id: i64, accepted: bool) -> Result<()> {
        self.transition(db, id, "sending", if accepted { "sent" } else { "drafts" })
    }
}
impl Drop for Delivery {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_attempt_needs_explicit_resolution() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rb-send-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let path = dir.join("mail.sqlite3");
        let raw = b"To: a@example.org\nBcc: b@example.org\nSubject: Prueba\n\nbody";
        let id = {
            let db = Store::open(&path)?;
            let id = db.save(raw, "outbox", None)?;
            assert_eq!(db.list("outbox", "", 0)?[0].folder, "outbox");
            let id = db.save(raw, "drafts", Some(id))?;
            let lease = Delivery::lock(&path)?;
            assert!(Delivery::lock(&path).is_err());
            lease.start(&db, id)?;
            assert!(lease.start(&db, id).is_err());
            assert!(db.save(raw, "drafts", Some(id)).is_err());
            assert!(db.move_messages(&[id], "archive").is_err());
            db.action(id, "trash")?;
            id
        };
        {
            let db = Store::open(&path)?;
            assert_eq!(db.list("outbox", "", 0)?[0].folder, "sending");
            assert!(db.list("drafts", "", 0)?.is_empty());
            let lease = Delivery::lock(&path)?;
            lease.resolve(&db, id, false)?;
            assert_eq!(db.list("drafts", "", 0)?[0].id, id);
            lease.start(&db, id)?;
            lease.resolve(&db, id, true)?;
            assert!(lease.resolve(&db, id, false).is_err());
            assert_eq!(db.list("sent", "", 0)?[0].id, id);
            assert_eq!(db.raw(id)?, raw);
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}

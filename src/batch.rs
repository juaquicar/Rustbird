//! User-requested checks. Only one mailbox is on the wire at a time.
//! Each folder commits independently, so cancelling retains completed work.
use super::{App, Session, receiving, ui};
use rustbird::{
    Result,
    store::Store,
    transport::{Account, authentication_rejected},
};
use serde_json::json;
use std::{collections::HashSet, path::PathBuf, thread, time::Duration};

#[derive(Default)]
struct Batch {
    stopped: bool,
    results: Vec<String>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        ui("batch-progress", json!({}));
    }
}

impl Batch {
    fn run<T: Send + 'static>(
        &mut self,
        title: &str,
        work: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let job = thread::spawn(work);
        while !job.is_finished() {
            self.stopped |= ui("batch-progress", json!({"title":title}))["cancelled"] == true;
            thread::sleep(Duration::from_millis(50));
        }
        job.join().map_err(|_| "Se interrumpió la recepción")?
    }
    fn check(&mut self, title: &str, account: Account, path: PathBuf, key: String) -> Result<()> {
        let result = self.run(title, move || {
            let db = Store::open(&path)?;
            if !Session::configuration(&db)?.valid_for(&account) {
                return Err("La configuración de la cuenta ha cambiado".into());
            }
            Ok(receiving::receive(&account, &db, &key, false, false)?.0)
        });
        match result {
            Ok(info) => self.results.push(format!("{title} · {info}")),
            Err(e) => {
                self.results.push(format!("{title} · {e}"));
                if authentication_rejected(e.as_ref()) {
                    return Err(e);
                }
            }
        }
        Ok(())
    }
    fn finish(&self) {
        ui("batch-progress", json!({}));
        ui(
            "batch-result",
            json!({"cancelled":self.stopped,"lines":self.results}),
        );
    }
}

impl App {
    fn other_account(&mut self, id: i64) -> Result<(Account, PathBuf)> {
        if let Some(peer) = self.peer_account(id)? {
            return Ok(peer);
        }
        let (path, db) = self
            .profiles
            .as_ref()
            .ok_or("Perfil temporal")?
            .open_mailbox(id)?;
        let mut session = Session::restore(&db)?.ok_or("Faltan credenciales en el llavero")?;
        if session.due() {
            if !session.authorize(false)? {
                return Err("Renovación cancelada".into());
            }
            session.update_vault()?;
        }
        Ok((session.account, path))
    }
    pub(super) fn check_profiles(&mut self) -> Result<()> {
        let profiles = self.profiles.as_ref().ok_or("Perfil temporal")?.list()?;
        let mut batch = Batch::default();
        for (i, (id, email)) in profiles.iter().enumerate() {
            if batch.stopped {
                break;
            }
            if email.is_empty() {
                continue;
            }
            let active = *id == self.profile_id;
            let info = if active {
                self.renew()?;
                Ok((self.account()?, self.path.clone()))
            } else {
                self.other_account(*id)
            };
            let (a, path) = match info {
                Ok((a, path)) if !a.password.is_empty() && !a.imap.is_empty() => (a, path),
                Ok(_) => {
                    batch.results.push(format!(
                        "{email} · Falta iniciar sesión o configurar el servidor"
                    ));
                    continue;
                }
                Err(e) => {
                    batch.results.push(format!("{email} · {e}"));
                    continue;
                }
            };
            let title = format!("{} / {} · {email}", i + 1, profiles.len());
            if let Err(e) = batch.check(&title, a, path, "inbox".into()) {
                if active {
                    self.stop_auth(&e.to_string())?;
                } else {
                    self.pause_peer(*id, &e.to_string());
                }
            }
        }
        if batch.results.is_empty() {
            batch
                .results
                .push("Configura una cuenta de correo para recibir mensajes.".into());
        }
        batch.finish();
        self.refresh(self.selected.as_ref().map(|m| m.id))
    }
    pub(super) fn check_folders(&mut self) -> Result<()> {
        let a = self.account()?;
        if !a.uses_imap() {
            return Err("Esta operación requiere IMAP".into());
        }
        let mut batch = Batch::default();
        let server = a.imap.clone();
        let entries = match batch.run("Buscando carpetas IMAP…", move || a.imap_folders()) {
            Ok(rows) => rows,
            Err(e) if authentication_rejected(e.as_ref()) => return self.stop_auth(&e.to_string()),
            Err(e) => return Err(e),
        };
        self.db.map_folders(&server, &entries)?;
        let available: HashSet<_> = entries.iter().map(|(wire, _)| wire).collect();
        let mut folders = vec![("inbox".to_owned(), "Recibidos".to_owned())];
        for (key, label) in self.db.server_folders(&server)? {
            if let Some(wire) = self.db.wire_name(&server, &key)?
                && available.contains(&wire)
            {
                folders.push((key, label));
            }
        }
        for (i, (key, label)) in folders.iter().enumerate() {
            if batch.stopped {
                break;
            }
            self.renew()?;
            let a = self.account()?;
            if a.password.is_empty() || a.imap != server {
                batch.results.push("Se ha interrumpido la sesión".into());
                break;
            }
            let title = format!("{} / {} · {label}", i + 1, folders.len());
            if let Err(e) = batch.check(&title, a, self.path.clone(), key.clone()) {
                self.stop_auth(&e.to_string())?;
                break;
            }
        }
        batch.finish();
        self.refresh(self.selected.as_ref().map(|m| m.id))
    }
}

impl App {
    pub(super) fn history(&mut self) -> Result<()> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
        let account = self.account()?;
        let folder = self.folder.clone();
        if self.global
            || !account.uses_imap()
            || (folder != "inbox" && self.db.wire_name(&account.imap, &folder)?.is_none())
        {
            return Err("Selecciona Recibidos o una carpeta IMAP de esta cuenta".into());
        }
        if ui("confirm-history", json!({}))["ok"] != true {
            return Ok(());
        }
        let mut batch = Batch::default();
        let cancel = AtomicBool::new(false);
        let current = AtomicUsize::new(0);
        let total = AtomicUsize::new(0);
        let path = self.path.clone();
        let result = thread::scope(|scope| {
            let job = scope.spawn(|| {
                account.imap_history(&Store::open(&path)?, &folder, |done, count| {
                    current.store(done, Relaxed);
                    total.store(count, Relaxed);
                    !cancel.load(Relaxed)
                })
            });
            while !job.is_finished() {
                let n = total.load(Relaxed);
                let title = if n == 0 {
                    "Consultando el historial IMAP…".into()
                } else {
                    format!("Historial IMAP · {} de {n}", current.load(Relaxed) + 1)
                };
                if ui("batch-progress", json!({"title":title,"history":true}))["cancelled"] == true
                {
                    cancel.store(true, Relaxed);
                    batch.stopped = true;
                }
                thread::sleep(Duration::from_millis(50));
            }
            job.join().map_err(|_| "Recepción interrumpida")?
        });
        match result {
            Ok(report) => batch.results.push(report.to_string()),
            Err(e) => {
                if authentication_rejected(e.as_ref()) {
                    self.stop_auth(&e.to_string())?;
                }
                batch.results.push(e.to_string());
            }
        }
        batch.finish();
        self.refresh(self.selected.as_ref().map(|m| m.id))
    }
}

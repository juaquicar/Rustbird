//! Each account has its own IDLE socket, retry clock and queue. Mail workers
//! open their own SQLite connections. Qt, OAuth and keyring prompts remain on
//! the desktop thread. An account never runs two mail checks simultaneously.
use super::{App, Session, error, json, status, ui};
use rustbird::{
    Result,
    store::Store,
    transport::{
        Account, authentication_rejected,
        idle::{Event, Listener},
    },
};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MAX_TRANSFERS: usize = 4;
#[derive(Default)]
pub(super) struct Background {
    pub session: Option<Session>,
    listener: Option<Listener>,
    idle: bool,
    fallback: bool,
    interval: u64,
    next: Option<Instant>,
    pending: bool,
    listing: bool,
    opening: Option<String>,
    all_folders: bool,
    discover: bool,
    folders: VecDeque<String>,
    parallel: bool,
    alerts: bool,
    retry: Option<Instant>,
    failures: u32,
    worker: Option<JoinHandle<Result<Check>>>,
    current: String,
    last: String,
}
pub(super) struct Peer {
    state: Background,
    db: Store,
    path: PathBuf,
}

pub(super) type Peers = BTreeMap<i64, Peer>;

#[derive(Default)]
struct Check {
    report: String,
    added: bool,
    more: bool,
    folders: Vec<String>,
}

pub(super) fn list_folders(account: &Account, db: &Store) -> Result<String> {
    let entries = account.imap_folders()?;
    let count = db.map_folders(&account.imap, &entries)?;
    Ok(match count {
        0 => "El servidor solo ofrece Recibidos o no tiene más carpetas accesibles.".into(),
        1 => "1 carpeta IMAP disponible. Selecciónala para ver sus mensajes.".into(),
        _ => format!("{count} carpetas IMAP disponibles. Selecciona una para ver sus mensajes."),
    })
}

// Opening a folder is a read-only preview, even if periodic flag sync is enabled.
fn open_folder(account: &Account, db: &Store, key: &str) -> Result<String> {
    let wire = db
        .wire_name(&account.imap, key)?
        .ok_or("Carpeta IMAP desconocida")?;
    Ok(account.sync_imap_folder(db, &wire, key, false)?.to_string())
}

fn check(
    account: &Account,
    db: &Store,
    folder: &str,
    older: bool,
    automatic: bool,
    discover: bool,
) -> Result<Check> {
    let wire = db.wire_name(&account.imap, folder)?;
    let (report, changes) = if account.uses_imap() && db.setting("bidirectional")? == "1" {
        let key = if wire.is_some() { folder } else { "inbox" };
        let (report, changes) = account.sync_two_way(db, key, older)?;
        (report, Some(changes))
    } else if let Some(name) = &wire {
        (account.sync_imap_folder(db, name, folder, older)?, None)
    } else {
        (account.sync(db, older)?, None)
    };
    let added = report.added > 0;
    let more = account.uses_imap() && report.full_imap_page();
    let mut result = if automatic && !added {
        String::new()
    } else {
        report.to_string()
    };
    if let Some(changes) = changes
        && (!automatic
            || changes.pulled + changes.pushed + changes.recovered + changes.conflicts > 0)
    {
        if !result.is_empty() {
            result.push_str(" · ");
        }
        result.push_str(&changes.to_string());
    }
    let mut folders = Vec::new();
    if discover {
        let entries = account.imap_folders()?;
        db.map_folders(&account.imap, &entries)?;
        let live: HashSet<_> = entries.iter().map(|(wire, _)| wire).collect();
        for (key, _) in db.server_folders(&account.imap)? {
            if let Some(wire) = db.wire_name(&account.imap, &key)?
                && live.contains(&wire)
            {
                folders.push(key);
            }
        }
    }
    Ok(Check {
        report: result,
        added,
        more,
        folders,
    })
}
pub(super) fn receive(
    account: &Account,
    db: &Store,
    folder: &str,
    older: bool,
    automatic: bool,
) -> Result<(String, bool)> {
    let result = check(account, db, folder, older, automatic, false)?;
    Ok((result.report, result.added))
}

impl Background {
    fn delay(&mut self) -> u64 {
        let seconds = (5u64 << self.failures.min(6)).min(300);
        self.failures = self.failures.saturating_add(1);
        self.retry = Some(Instant::now() + Duration::from_secs(seconds));
        seconds
    }
    fn reset(&mut self) {
        self.failures = 0;
        self.retry = None;
    }
    pub fn reset_preferences(&mut self) {
        *self = Self {
            session: self.session.take(),
            ..Default::default()
        };
    }
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn persistent(&self) -> bool {
        self.parallel && self.session.is_some()
    }
    fn enabled(&self) -> bool {
        self.idle || self.interval > 0
    }
    fn watch(&self) -> bool {
        self.busy()
            || self.listing
            || self.opening.is_some()
            || self.enabled()
            || self.retry.is_some()
            || self
                .session
                .as_ref()
                .is_some_and(|s| !s.provider.is_empty())
    }
    fn plan(&mut self, now: Instant) {
        let minutes = match self.interval {
            0 if self.fallback || self.all_folders => 5,
            n => n,
        };
        self.next = (minutes > 0).then(|| now + Duration::from_secs(minutes * 60));
    }
    fn configure(&mut self, db: &Store) -> Result<()> {
        let Some(s) = self.session.as_ref() else {
            return Ok(());
        };
        if !s.matches(db)? {
            return Err("Ha cambiado la configuración de la cuenta".into());
        }
        let a = &s.account;
        if a.imap.is_empty() || (a.password.is_empty() && !s.renewable()) {
            return Ok(());
        }
        self.idle = a.uses_imap() && db.setting("idle")? == "1";
        let minutes = db.setting("interval")?.parse::<u64>().unwrap_or_default();
        self.interval = if matches!(minutes, 5 | 10 | 15 | 30 | 60) {
            minutes
        } else {
            0
        };
        self.parallel = self.enabled() && !s.slot.is_empty() && db.setting("parallel")? == "1";
        self.alerts = db.setting("alerts")? == "1";
        self.all_folders = self.enabled() && a.uses_imap() && db.setting("all_folders")? == "1";
        self.listing = a.uses_imap() && !db.has_server_folders(&a.imap)?;
        self.plan(Instant::now());
        if self.parallel && !self.idle {
            self.pending = true;
            self.discover = self.all_folders;
        }
        self.renew(db)?;
        self.listen();
        Ok(())
    }
    fn listen(&mut self) {
        if self.idle
            && !self.fallback
            && self.listener.is_none()
            && self.retry.is_none()
            && let Some(s) = &self.session
            && !s.expired()
        {
            self.listener = Some(Listener::start(s.account.clone()));
        }
    }
    fn renew(&mut self, db: &Store) -> Result<()> {
        let Some(s) = self.session.as_mut() else {
            return Ok(());
        };
        if !s.due() {
            return Ok(());
        }
        if !s.matches(db)? {
            return Err("Ha cambiado la configuración".into());
        }
        if !s.renewable() {
            if s.expired() {
                return Err("La autorización ha caducado".into());
            }
            return Ok(());
        }
        match s.authorize(false) {
            Ok(true) => {
                if let Err(e) = s.update_vault() {
                    error(&format!(
                        "Sesión renovada. No se pudo actualizar el llavero · {e}"
                    ));
                }
                self.listener = None;
                self.reset();
                self.listen();
            }
            Err(e) if e.is::<super::session::TemporaryFailure>() => {
                self.listener = None;
                let seconds = self.delay();
                self.last = format!("OAuth2 inaccesible. Nuevo intento en {seconds} s.");
            }
            Err(e) => return Err(e),
            Ok(false) => return Err("Renovación cancelada".into()),
        }
        Ok(())
    }
    fn suspend(&mut self, reason: &str) {
        *self = Self {
            last: format!("{reason} · Pulsa Recibir para identificarte de nuevo."),
            ..Default::default()
        };
    }
    fn signals(&mut self, now: Instant) -> Result<()> {
        if self.next.is_some_and(|at| at <= now) {
            self.pending = true;
            self.discover |= self.all_folders;
            self.plan(now);
        }
        while let Some(event) = self.listener.as_ref().and_then(Listener::try_recv) {
            match event {
                Event::Connected | Event::Changed => {
                    self.pending = true;
                    self.discover |= event == Event::Connected && self.all_folders;
                }
                Event::Reconnecting => {
                    self.last = "IMAP desconectado. Intentando reconectar…".into()
                }
                Event::Unsupported => {
                    self.listener = None;
                    self.fallback = true;
                    self.pending = true;
                    self.discover |= self.all_folders;
                    self.plan(now);
                    self.last = "IDLE no disponible. Comprobación periódica activada.".into();
                }
                Event::AuthFailed => return Err("IMAP rechazó la identificación".into()),
            }
        }
        Ok(())
    }
    fn finish(&mut self, result: Result<Check>) -> Result<bool> {
        let key = std::mem::take(&mut self.current);
        match result {
            Ok(check) => {
                self.reset();
                let listed = !check.folders.is_empty();
                for folder in check.folders {
                    if !self.folders.contains(&folder) {
                        self.folders.push_back(folder);
                    }
                }
                if check.more {
                    if key == "inbox" {
                        self.pending = true;
                    } else {
                        self.folders.push_back(key.clone())
                    }
                }
                if self.alerts && key == "inbox" && check.added {
                    ui("notify", json!({}));
                }
                let visible = !check.report.is_empty();
                self.last = if visible {
                    check.report
                } else {
                    "Al día".into()
                };
                Ok(visible || listed)
            }
            Err(e) if authentication_rejected(e.as_ref()) => Err(e),
            Err(e) => {
                // A missing remote subfolder must never stall Recibidos.
                if key == "inbox" {
                    self.pending = true;
                    let seconds = self.delay();
                    self.last = format!("Nuevo intento en {seconds} s · {e}");
                } else if key == "list" {
                    self.last = format!("No se pudieron cargar las carpetas IMAP · {e}");
                } else {
                    self.last = format!("No se pudo comprobar una carpeta · {e}");
                }
                Ok(true)
            }
        }
    }
    fn tick(&mut self, db: &Store, path: &Path, may_start: bool) -> Result<bool> {
        let mut visible = false;
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let task = self.worker.take().unwrap();
            visible = self.finish(task.join().map_err(|_| "Se interrumpió la recepción")?)?;
        }
        if self.busy() {
            return Ok(visible);
        }
        let now = Instant::now();
        self.signals(now)?;
        if self.retry.is_some_and(|at| at > now) {
            return Ok(visible);
        }
        self.retry = None;
        self.renew(db)?;
        self.listen();
        if self.retry.is_some()
            || !may_start
            || (!self.listing
                && self.opening.is_none()
                && (!self.enabled() || (!self.pending && self.folders.is_empty())))
        {
            return Ok(visible);
        }
        let s = self.session.as_ref().ok_or("Falta la sesión de correo")?;
        if !s.matches(db)? || s.expired() {
            return Err("La sesión de correo ya no es válida".into());
        }
        let opening = self.opening.take();
        let preview = opening.is_some();
        let key = if let Some(key) = opening {
            key
        } else if std::mem::take(&mut self.listing) {
            "list".into()
        } else if std::mem::take(&mut self.pending) {
            "inbox".into()
        } else {
            self.folders.pop_front().unwrap()
        };
        let discover = key == "inbox" && std::mem::take(&mut self.discover);
        self.current = key.clone();
        let account = s.account.clone();
        let path = path.to_owned();
        self.worker = Some(thread::spawn(move || {
            let db = Store::open(&path)?;
            let report = if key == "list" {
                list_folders(&account, &db)?
            } else if preview {
                open_folder(&account, &db, &key)?
            } else {
                return check(&account, &db, &key, false, true, discover);
            };
            Ok(Check {
                report,
                ..Default::default()
            })
        }));
        Ok(visible)
    }
    fn description(&self) -> String {
        let mode = if self.current == "list" {
            "Buscando carpetas IMAP"
        } else if self.busy() {
            "Recibiendo"
        } else if self.retry.is_some() {
            "Reintentando"
        } else if self.listener.is_some() {
            "IMAP IDLE"
        } else if self.next.is_some() {
            "Periódica"
        } else {
            "En pausa"
        };
        if self.last.is_empty() {
            mode.to_owned()
        } else {
            format!("{mode} · {}", self.last)
        }
    }
}

impl App {
    pub(super) fn request_listing(&mut self, pending: bool) {
        self.background.listing = pending && self.interactive && self.background.session.is_some();
        self.timers();
    }
    pub(super) fn preview_folder(&mut self) -> Result<()> {
        self.background.opening = None;
        if self.interactive
            && self.folder.starts_with("local-imap-")
            && self.db.folder_stats(&self.folder)?.0 == 0
        {
            let account = self.account()?;
            if account.password.is_empty() {
                status("Pulsa F5 para conectarte y descargar los mensajes de esta carpeta.");
            } else if account.uses_imap()
                && self.db.wire_name(&account.imap, &self.folder)?.is_some()
            {
                status("Cargando mensajes de la carpeta IMAP…");
                self.background.opening = Some(self.folder.clone());
                self.timers();
                self.background_event()?;
            }
        }
        Ok(())
    }

    fn timers(&self) {
        let watch = self.interactive
            && (self.background.watch() || self.peers.values().any(|p| p.state.watch()));
        ui("schedule", json!({"profile":self.profile_id,"watch":watch}));
    }
    pub(super) fn schedule(&mut self) -> Result<()> {
        if self.interactive {
            self.background.configure(&self.db)?;
        }
        self.timers();
        Ok(())
    }
    pub(super) fn restore_session(&mut self) -> Result<()> {
        if !self.interactive {
            return Ok(());
        }
        if let Some(peer) = self.peers.remove(&self.profile_id) {
            self.background = peer.state;
            self.timers();
            if !self.background.last.is_empty() {
                status(&self.background.last);
            }
            return Ok(());
        }
        match Session::restore(&self.db) {
            Ok(s) => self.background.session = s,
            Err(e) => status(&format!("Cuenta sin conectar · {e}")),
        }
        if let Err(e) = self.schedule() {
            self.stop_auth(&e.to_string())?;
        }
        Ok(())
    }
    pub(super) fn park(&mut self, path: PathBuf, db: Store) {
        let state = std::mem::take(&mut self.background);
        if state.persistent() {
            self.peers.insert(self.profile_id, Peer { path, db, state });
        }
    }
    pub(super) fn start_peers(&mut self) -> Result<()> {
        if !self.interactive {
            return Ok(());
        }
        let Some(profiles) = &self.profiles else {
            return Ok(());
        };
        for (id, email) in profiles.list()? {
            if id == self.profile_id || email.is_empty() {
                continue;
            }
            let Ok((path, db)) = profiles.open_mailbox(id) else {
                continue;
            };
            if db.setting("parallel")? != "1" || db.setting("secret_slot")?.is_empty() {
                continue;
            }
            let mut state = Background::default();
            let start = Session::restore(&db).and_then(|session| {
                state.session = session;
                state.configure(&db)
            });
            if let Err(e) = start {
                state.suspend(&e.to_string());
            }
            if state.persistent() || !state.last.is_empty() {
                self.peers.insert(id, Peer { state, path, db });
            }
        }
        self.timers();
        Ok(())
    }
    pub(super) fn stop_auth(&mut self, reason: &str) -> Result<()> {
        self.background.suspend(reason);
        self.timers();
        status(&self.background.last);
        Ok(())
    }
    pub(super) fn renew(&mut self) -> Result<()> {
        if let Err(e) = self.background.renew(&self.db) {
            self.stop_auth(&e.to_string())?;
        }
        Ok(())
    }
    pub(super) fn background_event(&mut self) -> Result<()> {
        if !self.interactive {
            return Ok(());
        }
        let mut refresh = false;
        if self.job.is_none() {
            match self
                .background
                .tick(&self.db, &self.path, !self.background.busy())
            {
                Ok(true) => {
                    status(&self.background.last);
                    refresh = true;
                }
                Ok(false) => {}
                Err(e) => self.stop_auth(&e.to_string())?,
            }
        }
        let mut free = (MAX_TRANSFERS - 1)
            .saturating_sub(self.peers.values().filter(|p| p.state.busy()).count());
        // Rotate the starting point so a large history cannot starve the
        // next account while all transfer slots are in use.
        let mut ids: Vec<_> = self.peers.keys().copied().collect();
        let start = ids.partition_point(|id| *id <= self.last_peer);
        ids.rotate_left(start);
        for id in ids {
            let p = self.peers.get_mut(&id).unwrap();
            let before = p.state.busy();
            if let Err(e) = p.state.tick(&p.db, &p.path, !before && free > 0) {
                p.state.suspend(&e.to_string());
                status(&format!("{} · {}", p.db.setting("email")?, p.state.last));
            }
            if !before && p.state.busy() {
                self.last_peer = id;
                free = free.saturating_sub(1);
            }
        }
        if refresh {
            self.refresh(self.selected.as_ref().map(|m| m.id))?;
        }
        if !self.background.watch() && !self.peers.values().any(|p| p.state.watch()) {
            self.timers();
        }
        Ok(())
    }
    pub(super) fn peer_account(&mut self, id: i64) -> Result<Option<(Account, PathBuf)>> {
        let Some(p) = self.peers.get_mut(&id) else {
            return Ok(None);
        };
        if p.state.busy() {
            return Err("Ya se está comprobando".into());
        }
        p.state.renew(&p.db)?;
        let s = p
            .state
            .session
            .as_ref()
            .ok_or("Vuelve a iniciar sesión en esta cuenta")?;
        if s.expired() || !s.matches(&p.db)? {
            return Err("La sesión de correo ha caducado".into());
        }
        Ok(Some((s.account.clone(), p.path.clone())))
    }
    pub(super) fn pause_peer(&mut self, id: i64, reason: &str) {
        if let Some(p) = self.peers.get_mut(&id) {
            p.state.suspend(reason);
        }
    }
    pub(super) fn sync_status(&mut self) -> Result<()> {
        let profiles = self.profiles.as_ref().ok_or("Perfil temporal")?;
        let mut rows = Vec::new();
        for (id, name) in profiles.list()? {
            let state = if id == self.profile_id {
                Some(&self.background)
            } else {
                self.peers.get(&id).map(|p| &p.state)
            };
            let description = state
                .map(Background::description)
                .unwrap_or_else(|| "Solo al abrir esta cuenta".into());
            rows.push(json!({"account":if name.is_empty(){"Correo local"}else{&name},"status":description,"id":id}));
        }
        if let Some(id) = ui("sync-status", json!({"rows":rows}))["profile"].as_i64() {
            self.switch(id)?;
        }
        Ok(())
    }
    pub(super) fn finished(&mut self, result: Result<(String, bool)>) -> Result<()> {
        match result {
            Ok((report, _)) => status(&report),
            Err(e) if authentication_rejected(e.as_ref()) => self.stop_auth(&e.to_string())?,
            Err(e) => {
                status("Operación interrumpida");
                error(&e.to_string());
            }
        }
        self.refresh(self.selected.as_ref().map(|m| m.id))?;
        self.background_event()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_is_capped_and_independent() {
        let mut state = Background::default();
        let second = Background::default();
        assert_eq!(
            [(); 10].map(|_| state.delay()),
            [5, 10, 20, 40, 80, 160, 300, 300, 300, 300]
        );
        assert!(second.retry.is_none());
        state.reset();
        assert!(state.retry.is_none());
        assert_eq!(state.delay(), 5);
    }
    #[test]
    fn periodic_fallback_and_folder_discovery_have_independent_deadlines() -> Result<()> {
        let now = Instant::now();
        let mut a = Background {
            fallback: true,
            idle: true,
            ..Default::default()
        };
        let mut b = Background {
            interval: 10,
            all_folders: true,
            ..Default::default()
        };
        a.plan(now);
        b.plan(now);
        a.signals(now + Duration::from_secs(300))?;
        b.signals(now + Duration::from_secs(300))?;
        assert!(a.pending && !b.pending);
        b.signals(now + Duration::from_secs(600))?;
        assert!(b.pending && b.discover);
        Ok(())
    }
    #[test]
    fn drain_full_pages_without_duplicating_discovered_folders() -> Result<()> {
        let mut b = Background::default();
        for more in [true, false] {
            b.current = "inbox".into();
            b.pending = false;
            b.finish(Ok(Check {
                more,
                added: false,
                report: String::new(),
                folders: vec!["archive".into()],
            }))?;
            assert_eq!(b.pending, more);
            assert_eq!(b.folders.len(), 1);
        }
        Ok(())
    }
}

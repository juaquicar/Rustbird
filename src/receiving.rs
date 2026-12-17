//! All work that changes the active mailbox is serialized by the desktop loop.
//! The IMAP listener can only request a check. It never writes to the store.
use super::{App, Session, error, json, status, ui};
use rustbird::{
    Result,
    store::Store,
    transport::{
        Account, authentication_rejected,
        idle::{Event, Listener},
    },
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Background {
    listener: Option<Listener>,
    fallback: bool,
    enabled: bool,
    pending: bool,
    retry: Option<Instant>,
    failures: u32,
}

impl Background {
    fn delay(&mut self) -> u64 {
        let delay = (5u64 << self.failures.min(6)).min(300);
        self.failures = self.failures.saturating_add(1);
        self.retry = Some(Instant::now() + Duration::from_secs(delay));
        delay
    }
    fn reset(&mut self) {
        self.failures = 0;
        self.retry = None;
    }
}

pub(super) fn receive(
    account: &Account,
    db: &Store,
    folder: &str,
    older: bool,
    automatic: bool,
) -> Result<(String, bool)> {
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
    Ok((result, added))
}

impl App {
    pub(super) fn schedule(&mut self) -> Result<()> {
        let a = self.account()?;
        let ready = !a.password.is_empty() && !a.imap.is_empty() && self.interactive;
        let idle = ready && a.uses_imap() && self.db.setting("idle")? == "1";
        let state = &mut self.background;
        let mut minutes = if ready {
            self.db
                .setting("interval")?
                .parse::<u32>()
                .unwrap_or_default()
        } else {
            0
        };
        if !matches!(minutes, 5 | 10 | 15 | 30 | 60) {
            minutes = 0;
        }
        if !idle || state.retry.is_some() && self.session.as_ref().is_some_and(Session::due) {
            state.listener = None;
            state.fallback = false;
        } else if state.fallback {
            if minutes == 0 {
                minutes = 5;
            }
        } else if state.listener.is_none() {
            state.listener = Some(Listener::start(a));
        }
        state.enabled = minutes > 0 || idle;
        let watch = state.listener.is_some()
            || state.retry.is_some()
            || state.pending
            || self
                .session
                .as_ref()
                .is_some_and(|s| !s.provider.is_empty());
        ui(
            "schedule",
            json!({"profile":self.profile_id,"minutes":minutes,"watch":watch}),
        );
        Ok(())
    }

    pub(super) fn restore_session(&mut self) -> Result<()> {
        if self.interactive {
            match Session::restore(&self.db) {
                Ok(session) => self.session = session,
                Err(e) => status(&format!("Cuenta sin conectar · {e}")),
            }
            self.renew()?;
        }
        self.schedule()
    }
    pub(super) fn stop_auth(&mut self, reason: &str) -> Result<()> {
        self.session = None;
        self.background = Background::default();
        self.schedule()?;
        status(&format!(
            "{reason} · Pulsa Recibir para identificarte de nuevo."
        ));
        Ok(())
    }
    pub(super) fn renew(&mut self) -> Result<()> {
        let Some(s) = self.session.as_mut() else {
            return Ok(());
        };
        if !s.due() {
            return Ok(());
        }
        if !s.matches(&self.db)? {
            return self.stop_auth("Ha cambiado la configuración");
        }
        if !s.renewable() {
            if s.expired() {
                self.stop_auth("La autorización ha caducado")?;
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
                self.background.listener = None;
                self.background.reset();
                self.schedule()?;
            }
            Err(e) if e.is::<super::session::TemporaryFailure>() => {
                self.background.listener = None;
                let seconds = self.background.delay();
                status(&format!(
                    "Servicio OAuth2 inaccesible. Nuevo intento en {seconds} s."
                ));
                self.schedule()?;
            }
            Err(e) => self.stop_auth(&e.to_string())?,
            Ok(false) => self.stop_auth("Renovación cancelada")?,
        }
        Ok(())
    }
    pub(super) fn background_event(&mut self, periodic: bool) -> Result<()> {
        if periodic && self.background.enabled {
            self.background.pending = true;
        }
        if self.job.is_some() || !self.interactive {
            return Ok(());
        }
        if let Some(at) = self.background.retry {
            if Instant::now() < at {
                return Ok(());
            }
            self.background.retry = None;
        }
        self.renew()?;
        if self.background.retry.is_some() {
            return Ok(());
        }
        while let Some(event) = self
            .background
            .listener
            .as_ref()
            .and_then(Listener::try_recv)
        {
            match event {
                Event::Connected | Event::Changed => self.background.pending = true,
                Event::Reconnecting => status("IMAP desconectado. Intentando reconectar…"),
                Event::Unsupported => {
                    self.background.listener = None;
                    self.background.fallback = true;
                    self.background.pending = true;
                    self.schedule()?;
                    status("El servidor no admite IDLE. Se comprobará el correo periódicamente.");
                }
                Event::AuthFailed => return self.stop_auth("IMAP rechazó la identificación"),
            }
        }
        if self.background.enabled && std::mem::take(&mut self.background.pending) {
            let a = self.account()?;
            if a.password.is_empty() {
                return self.stop_auth("No hay una sesión activa");
            }
            let path = self.path.clone();
            self.automatic = true;
            self.job = Some(std::thread::spawn(move || {
                receive(&a, &Store::open(&path)?, "inbox", false, true)
            }));
        }
        Ok(())
    }
    pub(super) fn finished(&mut self, result: Result<(String, bool)>) -> Result<()> {
        let automatic = std::mem::take(&mut self.automatic);
        match result {
            Ok((report, new_mail)) => {
                if automatic {
                    if self.background.failures != 0 {
                        self.background.reset();
                        self.schedule()?;
                        status("Conexión restablecida");
                    }
                    if report.is_empty() {
                        return self.background_event(false);
                    }
                    if new_mail && self.db.setting("alerts")? == "1" {
                        ui("notify", json!({}));
                    }
                }
                status(&report);
            }
            Err(e) if authentication_rejected(e.as_ref()) => self.stop_auth(&e.to_string())?,
            Err(e) if automatic => {
                let delay = self.background.delay();
                self.background.pending = true;
                self.schedule()?;
                status(&format!(
                    "No se pudo recibir el correo. Nuevo intento en {delay} s · {e}"
                ));
            }
            Err(e) => {
                status("Operación interrumpida");
                error(&e.to_string());
            }
        }
        self.refresh(self.selected.as_ref().map(|m| m.id))?;
        self.background_event(false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_is_capped_and_reset_on_success() {
        let mut state = Background::default();
        assert_eq!(
            [(); 10].map(|_| state.delay()),
            [5, 10, 20, 40, 80, 160, 300, 300, 300, 300]
        );
        state.reset();
        assert!(state.retry.is_none());
        assert_eq!(state.delay(), 5);
    }
}

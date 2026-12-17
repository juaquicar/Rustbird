//! Browser tokens, passwords and per-account Secret Service handles.
//! A public client ID may go into settings. Only the keyring may persist
//! passwords, client secrets or refresh tokens.
use super::{text, ui};
use rustbird::{
    Result,
    store::Store,
    transport::Account,
    vault::{self, Action},
};
use serde_json::{Value, json};
use std::io::Read;
use time::OffsetDateTime;

#[derive(Debug)]
pub(super) struct TemporaryFailure;
impl std::fmt::Display for TemporaryFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Servicio OAuth2 inaccesible")
    }
}
impl std::error::Error for TemporaryFailure {}
pub(super) struct Session {
    pub account: Account,
    pub provider: String,
    client_id: String,
    client_secret: String,
    refresh: String,
    expires: i64,
    pub slot: String,
}
fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn keychain(key: &str, action: Action) -> Result<Option<String>> {
    vault::run(key.into(), action, |show| {
        cfg!(test) || ui("keyring", json!({"show":show}))["cancelled"] != true
    })
}
fn config_key(a: &Account, provider: &str, client: &str, slot: &str) -> String {
    let data = json!([a.email, a.imap, a.smtp, a.oauth, provider, client, slot]);
    blake3::hash(data.to_string().as_bytes())
        .to_hex()
        .to_string()
}

impl Session {
    pub fn configuration(db: &Store) -> Result<Self> {
        Ok(Self {
            account: Account::load(db)?,
            provider: db.setting("provider")?,
            client_id: db.setting("oauth_client")?,
            slot: db.setting("secret_slot")?,
            client_secret: String::new(),
            refresh: String::new(),
            expires: 0,
        })
    }
    pub fn from_form(v: &Value) -> Result<Self> {
        let provider = text(v, "provider").to_owned();
        let browser = !provider.is_empty();
        let s = Self {
            account: Account {
                email: text(v, "email").to_owned(),
                imap: text(v, "imap").to_owned(),
                smtp: text(v, "smtp").to_owned(),
                password: if browser {
                    String::new()
                } else {
                    text(v, "password").to_owned()
                },
                oauth: browser || v["oauth"] == true,
            },
            provider,
            client_id: if browser {
                text(v, "client_id").to_owned()
            } else {
                String::new()
            },
            client_secret: if browser {
                text(v, "client_secret").to_owned()
            } else {
                String::new()
            },
            refresh: String::new(),
            expires: 0,
            slot: String::new(),
        };
        s.validate()?;
        Ok(s)
    }
    fn validate(&self) -> Result<()> {
        self.account.validate()?;
        if self.provider.is_empty() {
            return Ok(());
        }
        let a = &self.account;
        // Never allow an OAuth bearer token issued by one service to reach a
        // user-specified host. Verify both destinations again on restore.
        let allowed = match self.provider.as_str() {
            "google" => {
                matches!(a.imap.as_str(), "imap.gmail.com:993" | "imap.gmail.com")
                    && matches!(
                        a.smtp.as_str(),
                        "smtp.gmail.com:465" | "smtp.gmail.com:587" | "smtp.gmail.com"
                    )
            }
            "microsoft" => {
                matches!(
                    a.imap.as_str(),
                    "outlook.office365.com:993" | "outlook.office365.com"
                ) && matches!(
                    a.smtp.as_str(),
                    "smtp-mail.outlook.com:587" | "smtp.office365.com:587"
                )
            }
            _ => false,
        };
        if !allowed || !a.oauth {
            return Err("Los servidores deben coincidir con el proveedor de OAuth2. Revisa la configuración.".into());
        }
        if self.client_id.is_empty()
            || self.client_id.len() > 512
            || !self
                .client_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err(
                "Indica el identificador de cliente OAuth2 registrado para esta aplicación".into(),
            );
        }
        Ok(())
    }
    fn key(&self) -> String {
        config_key(&self.account, &self.provider, &self.client_id, &self.slot)
    }
    pub fn fields(&self) -> Value {
        let a = &self.account;
        json!({"email":a.email,"locked":!a.email.is_empty(),"imap":a.imap,"smtp":a.smtp,"oauth":a.oauth,"provider":self.provider,
             "client_id":self.client_id,"remember":!self.slot.is_empty()})
    }
    pub fn matches(&self, db: &Store) -> Result<bool> {
        Ok(self.key() == Self::configuration(db)?.key())
    }
    pub fn valid_for(&self, a: &Account) -> bool {
        a.email == self.account.email
            && a.imap == self.account.imap
            && a.smtp == self.account.smtp
            && a.oauth == self.account.oauth
    }
    pub fn restore(db: &Store) -> Result<Option<Self>> {
        let mut s = Self::configuration(db)?;
        if s.slot.is_empty() {
            return Ok(None);
        }
        s.validate()?;
        let data = keychain(&s.key(), Action::Read)?.ok_or(
            "El llavero no contiene las credenciales de esta cuenta. Identifícate de nuevo.",
        )?;
        let entry: Value =
            serde_json::from_str(&data).map_err(|_| "Credencial de Rustbird no válida")?;
        if s.provider.is_empty() {
            s.account.password = text(&entry, "password").to_owned();
            if s.account.password.is_empty() {
                return Err("Falta la contraseña en el llavero".into());
            }
        } else {
            s.refresh = text(&entry, "refresh").to_owned();
            s.client_secret = text(&entry, "client_secret").to_owned();
            if s.refresh.is_empty() {
                return Err("Vuelve a autorizar la cuenta en el navegador".into());
            }
        }
        s.validate()?;
        Ok(Some(s))
    }
    pub fn due(&self) -> bool {
        !self.provider.is_empty() && now() + 90 >= self.expires
    }
    pub fn renewable(&self) -> bool {
        !self.refresh.is_empty()
    }
    pub fn expired(&self) -> bool {
        !self.provider.is_empty() && now() >= self.expires
    }
    pub fn authorize(&mut self, interactive: bool) -> Result<bool> {
        self.exchange(interactive, ui)
    }
    fn exchange(
        &mut self,
        interactive: bool,
        call: impl FnOnce(&str, Value) -> Value,
    ) -> Result<bool> {
        self.validate()?;
        if self.provider.is_empty() {
            return Ok(true);
        }
        if !interactive && self.refresh.is_empty() {
            return Err("Vuelve a identificarte en el navegador".into());
        }
        let answer = call(
            "oauth",
            json!({"provider":self.provider,"email":self.account.email,"client_id":self.client_id,
            "client_secret":self.client_secret,"refresh":if interactive{""}else{self.refresh.as_str()}}),
        );
        if answer["retry"] == true {
            return Err(TemporaryFailure.into());
        }
        if let Some(reason) = answer["error"].as_str() {
            return Err(reason.to_owned().into());
        }
        if answer["access"].is_null() {
            return Ok(false);
        }
        let access = text(&answer, "access");
        let life = answer["expires_in"]
            .as_i64()
            .filter(|v| *v > 90 && *v <= 604800)
            .ok_or("Caducidad del token incorrecta")?;
        if access.is_empty()
            || access.len() > 65536
            || !access.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("El proveedor devolvió un token no válido".into());
        }
        self.expires = now() + life;
        self.account.password = access.to_owned();
        if !text(&answer, "refresh").is_empty() {
            self.refresh = text(&answer, "refresh").to_owned();
        }
        Ok(true)
    }
    fn payload(&self) -> Result<Value> {
        if self.provider.is_empty() {
            if self.account.password.is_empty() {
                return Err("No se proporcionó una contraseña para guardar".into());
            }
            if self.account.oauth {
                return Err("El token manual solo se admite durante esta sesión".into());
            }
            return Ok(json!({"password":self.account.password}));
        }
        if self.refresh.is_empty() {
            return Err("El proveedor no devolvió un token de renovación. La autorización durará esta sesión.".into());
        }
        Ok(json!({"refresh":self.refresh,"client_secret":self.client_secret}))
    }
    pub fn update_vault(&self) -> Result<()> {
        if self.slot.is_empty() {
            return Ok(());
        }
        keychain(&self.key(), Action::Write(self.payload()?.to_string()))?;
        Ok(())
    }
    pub fn clear(&self) -> Result<()> {
        if !self.slot.is_empty() {
            keychain(&self.key(), Action::Clear)?;
        }
        Ok(())
    }
    pub fn persist(&mut self, db: &Store, remember: bool, previous: Option<&Self>) -> Result<()> {
        // A failed in-place update must leave the previous key reachable.
        if remember
            && let Some(old) = previous
            && !old.slot.is_empty()
            && self.valid_for(&old.account)
            && self.provider == old.provider
            && self.client_id == old.client_id
        {
            self.slot.clone_from(&old.slot);
            return self.update_vault();
        }
        self.slot.clear();
        db.configure(&[
            ("provider", &self.provider),
            ("oauth_client", &self.client_id),
            ("secret_slot", ""),
        ])?;
        let stored = (|| -> Result<()> {
            if remember {
                let mut random = [0u8; 32];
                std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
                self.slot = blake3::hash(&random).to_hex().to_string();
                self.update_vault()?;
                if let Err(e) = db.configure(&[("secret_slot", &self.slot)]) {
                    let _ = self.clear();
                    return Err(e);
                }
            }
            Ok(())
        })();
        if stored.is_err() {
            self.slot.clear();
        }
        if let Some(old) = previous {
            old.clear()?;
        }
        stored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn google() -> Session {
        Session::from_form(&json!({"email":"a@example.org","imap":"imap.gmail.com:993","smtp":"smtp.gmail.com:465","provider":"google","client_id":"test-app","client_secret":"example-secret"})).unwrap()
    }
    #[test]
    fn rejects_override_before_browser_or_sending_a_token() {
        let mut s = google();
        s.account.smtp = "smtp.example.org:465".into();
        assert!(s.exchange(true, |_, _| panic!()).is_err());
        s.account.smtp = "smtp.gmail.com:465".into();
        s.account.imap = "imap.gmail.com.invalid:993".into();
        assert!(s.exchange(false, |_, _| panic!()).is_err());
    }
    #[test]
    fn refresh_rotates_and_preserves_when_omitted() -> Result<()> {
        let mut s = google();
        assert!(s.exchange(true, |_, a| {
            assert_eq!(a["refresh"], "");
            json!({"access":"access_1","refresh":"renew_1","expires_in":3600})
        })?);
        assert!(!s.due());
        s.expires = now() + 60;
        assert!(s.due());
        assert!(s.exchange(false, |_, a| {
            assert_eq!(a["refresh"], "renew_1");
            json!({"access":"access_2","refresh":"renew_2","expires_in":3600})
        })?);
        assert!(s.exchange(false, |_, a| {
            assert_eq!(a["refresh"], "renew_2");
            json!({"access":"access_3","expires_in":3600})
        })?);
        assert_eq!(s.payload()?["refresh"], "renew_2");
        assert!(!s.payload()?.to_string().contains("access_"));
        assert!(!s.fields().to_string().contains("example-secret"));
        Ok(())
    }
    #[test]
    fn binding_covers_both_hosts_method_and_profile() {
        let mut s = google();
        let key = s.key();
        s.slot = "other".into();
        assert_ne!(s.key(), key);
        s.slot.clear();
        s.account.smtp = "smtp.gmail.com:587".into();
        assert_ne!(s.key(), key);
        s.account.smtp = "smtp.gmail.com:465".into();
        s.account.oauth = false;
        assert_ne!(s.key(), key);
    }

    #[test]
    #[ignore = "scripts/test-keyring.sh provides an isolated secret service"]
    fn persisted_session_is_scoped_and_rotates() -> Result<()> {
        assert_eq!(
            std::env::var("RUSTBIRD_TEST_VAULT").as_deref(),
            Ok("isolated")
        );
        let path = std::env::temp_dir().join(format!("session-{}.sqlite3", std::process::id()));
        {
            let db = Store::open(&path)?;
            let mut s = google();
            s.account.save(&db)?;
            s.exchange(true,|_,_|json!({"access":"example-access-token","refresh":"example-refresh-token","expires_in":3600}))?;
            s.persist(&db, true, None)?;
            let mut restored = Session::restore(&db)?.unwrap();
            assert!(restored.account.password.is_empty());
            assert!(restored.expired());
            restored.exchange(false,|_,v|{
                assert_eq!(v["refresh"],"example-refresh-token");
                assert_eq!(v["client_secret"],"example-secret");
                json!({"access":"other-access-token","refresh":"rotated-refresh-token","expires_in":3600})
            })?;
            restored.update_vault()?;
            assert_eq!(
                Session::restore(&db)?.unwrap().refresh,
                "rotated-refresh-token"
            );
            let mut password = Session::from_form(
                &json!({"email":"a@example.org","smtp":"smtp.example.org","imap":"imap.example.org","password":"password-not-in-sqlite"}),
            )?;
            password.account.save(&db)?;
            password.persist(&db, true, Some(&restored))?;
            assert!(keychain(&restored.key(), Action::Read)?.is_none());
            assert_eq!(
                Session::restore(&db)?.unwrap().account.password,
                "password-not-in-sqlite"
            );
            db.configure(&[("smtp", "smtp2.example.org")])?;
            assert!(!password.matches(&db)?);
            assert!(Session::restore(&db).is_err());
            password.clear()?;
            assert!(keychain(&password.key(), Action::Read)?.is_none());
        }
        let bytes = std::fs::read(&path)?;
        for secret in [
            "example-secret",
            "password-not-in-sqlite",
            "access-token",
            "refresh-token",
        ] {
            assert!(!bytes.windows(secret.len()).any(|b| b == secret.as_bytes()));
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    #[ignore = "scripts/test-keyring.sh provides an isolated secret service and mail server"]
    fn seed_private_desktop() -> Result<()> {
        assert_eq!(
            std::env::var("RUSTBIRD_TEST_VAULT").as_deref(),
            Ok("isolated")
        );
        let port = std::env::var("RUSTBIRD_IDLE_TEST_PORT")?.parse::<u16>()?;
        let root = std::path::PathBuf::from(std::env::var("XDG_DATA_HOME")?).join("rustbird");
        std::fs::create_dir_all(&root)?;
        let path = root.join("mail.sqlite3");
        std::fs::File::create_new(&path)?;
        let db = Store::open(&path)?;
        let mut session = Session::from_form(
            &json!({"email":"test@example.org","imap":format!("127.0.0.1:{port}"),"password":"only-for-local-tests"}),
        )?;
        session.account.save(&db)?;
        session.persist(&db, true, None)?;
        db.configure(&[("idle", "1"), ("bidirectional", "1"), ("parallel", "1")])?;
        let profiles = rustbird::profiles::Profiles::open(&path)?;
        for (alias, enabled) in [("second", "1"), ("paused", "0")] {
            let mut s = Session::from_form(
                &json!({"email":format!("{alias}@example.org"),"imap":format!("127.0.0.1:{port}"),"password":format!("local-{alias}")}),
            )?;
            let id = profiles.add(&s.account)?;
            let (_, other) = profiles.open_mailbox(id)?;
            s.persist(&other, true, None)?;
            other.configure(&[("idle", "1"), ("bidirectional", "1"), ("parallel", enabled)])?;
        }
        Ok(())
    }
}

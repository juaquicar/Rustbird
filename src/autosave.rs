//! Each open editor owns one recovery slot in its own mailbox. Locks survive
//! neither a crash nor process exit. Never unlink the shared lock inode.
use super::{App, error, text, ui};
use rustbird::{Result, mail::Mail, store::Store};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    fs::{File, OpenOptions, TryLockError},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Default)]
pub(super) struct Editor {
    _lock: Option<File>,
    pub slot: Option<u32>,
    pub draft: Option<i64>,
    // Only the original draft's MIME parts can be restored. Newly chosen
    // files (including their names and paths) never enter the recovery data.
    pub origins: Vec<Option<usize>>,
    pub missing: bool,
    pub stale: bool,
}

impl Editor {
    fn lock(path: &Path, slot: u32) -> Result<Option<Self>> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path.with_extension(format!("compose-{slot}.lock")))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self {
                _lock: Some(file),
                slot: Some(slot),
                ..Self::default()
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn new(db: &Store, path: &Path) -> Result<Self> {
        if path == Path::new(":memory:") {
            return Ok(Self::default());
        }
        for slot in 0..=u32::MAX {
            if let Some(editor) = Self::lock(path, slot)?
                && db.setting(&Store::compose_key(slot))?.is_empty()
            {
                return Ok(editor);
            }
        }
        Err("No hay espacio para otra copia de recuperación".into())
    }

    fn write(&self, db: &Store, parent: &str, data: &Value) -> Result<()> {
        let slot = self.slot.ok_or("Perfil temporal")?;
        let parts = data["parts"].as_array().ok_or("Adjuntos no válidos")?;
        let mut origins = Vec::new();
        for part in parts {
            if let Some(index) = part.as_u64()
                && let Some(Some(original)) = self.origins.get(index as usize)
            {
                origins.push(*original);
            }
        }
        // Whitelist the editor fields. In particular do not persist login
        // details, filesystem paths, or any send/queue/confirmation flags.
        let saved = json!({
            "to":text(data,"to"), "cc":text(data,"cc"), "bcc":text(data,"bcc"),
            "subject":text(data,"subject"), "body":text(data,"body"), "html":text(data,"html"),
            "parent":parent, "draft":self.draft, "origins":origins,
            "missing":self.missing || origins.len() != parts.len(), "stale":self.stale,
        });
        db.configure(&[(&Store::compose_key(slot), &saved.to_string())])
    }

    pub fn discard(&self, db: &Store) -> Result<()> {
        if let Some(slot) = self.slot {
            db.discard_composition(slot)?;
        }
        Ok(())
    }

    fn restore(&mut self, db: &Store, data: &Value) -> Result<Mail> {
        let mut mail = Mail {
            to: text(data, "to").into(),
            cc: text(data, "cc").into(),
            bcc: text(data, "bcc").into(),
            subject: text(data, "subject").into(),
            body: text(data, "body").into(),
            html: data["html"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from),
            parent: text(data, "parent").into(),
            ..Mail::default()
        };
        self.draft = data["draft"].as_i64();
        self.missing = data["missing"] == true;
        self.stale = data["stale"] == true;
        if let Some(id) = self.draft {
            if !db.editable_draft(id)? {
                self.stale = true;
                self.draft = None;
                self.missing |= data["origins"].as_array().is_some_and(|p| !p.is_empty());
                return Ok(mail);
            }
            let original = db.get(id)?;
            for part in data["origins"]
                .as_array()
                .ok_or("Faltan datos del borrador")?
            {
                let index = part.as_u64().ok_or("Adjunto no válido")? as usize;
                if self.origins.contains(&Some(index)) {
                    return Err("Adjunto repetido".into());
                }
                mail.files.push(
                    original
                        .files
                        .get(index)
                        .ok_or("Adjunto no encontrado")?
                        .clone(),
                );
                self.origins.push(Some(index));
            }
        }
        Ok(mail)
    }

    pub fn dialog(&self, db: &Store, parent: &str, options: Value) -> Value {
        if self.slot.is_none() {
            return ui("compose", options);
        }
        let context = Context {
            editor: self,
            db,
            parent,
        };
        let input = CString::new(options.to_string()).unwrap();
        // Qt invokes the callback synchronously on this thread, only during
        // this call. Neither pointer is retained after the dialog closes.
        let output = unsafe {
            CStr::from_ptr(rustbird_compose(
                input.as_ptr(),
                snapshot,
                std::ptr::from_ref(&context).cast(),
            ))
        };
        serde_json::from_slice(output.to_bytes()).expect("Invalid desktop event")
    }
}

struct Context<'a> {
    editor: &'a Editor,
    db: &'a Store,
    parent: &'a str,
}
unsafe extern "C" fn snapshot(context: *const c_void, input: *const c_char) -> bool {
    // Both pointers live for this call and input is compact NUL-terminated JSON.
    let context = unsafe { &*context.cast::<Context<'_>>() };
    let bytes = unsafe { CStr::from_ptr(input) }.to_bytes();
    let Ok(data) = serde_json::from_slice(bytes) else {
        return false;
    };
    context
        .editor
        .write(context.db, context.parent, &data)
        .is_ok()
}
unsafe extern "C" {
    fn rustbird_compose(
        input: *const c_char,
        save: unsafe extern "C" fn(*const c_void, *const c_char) -> bool,
        context: *const c_void,
    ) -> *const c_char;
}

impl App {
    pub(super) fn recover_compositions(&mut self) {
        if self.interactive
            && let Err(e) = self.try_recovery()
        {
            error(&format!(
                "No se pudieron revisar las copias de recuperación ({e})"
            ));
        }
    }

    fn try_recovery(&mut self) -> Result<()> {
        for slot in self.db.pending_compositions()? {
            let Some(mut editor) = Editor::lock(&self.path, slot)? else {
                continue; // An editor in another process is still active.
            };
            let saved = self.db.setting(&Store::compose_key(slot))?;
            if saved.is_empty() {
                continue;
            }
            let data = serde_json::from_str::<Value>(&saved).unwrap_or_default();
            let damaged = !["to", "cc", "bcc", "subject", "body", "html"]
                .iter()
                .all(|key| data[key].is_string());
            let choice = ui(
                "recover-compose",
                json!({
                    "email":self.db.setting("email")?, "subject":text(&data,"subject"),
                    "missing":data["missing"], "edit":data["draft"].is_number(), "damaged":damaged
                }),
            );
            match text(&choice, "action") {
                "discard" => editor.discard(&self.db)?,
                "review" if !damaged => {
                    let result = editor
                        .restore(&self.db, &data)
                        .and_then(|mail| self.compose_editor("recover", mail, editor));
                    if let Err(e) = result {
                        error(&e.to_string());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustbird::{
        mail::{Attachment, Outgoing},
        outbox::Delivery,
    };

    #[test]
    fn concurrent_editors_and_restart_keep_private_fields_per_mailbox() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rustbird-compose-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let path = dir.join("mail.sqlite3");
        let other_path = dir.join("account-1.sqlite3");
        {
            let db = Store::open(&path)?;
            let other = Store::open(&other_path)?;
            let first = Editor::new(&db, &path)?;
            let second = Editor::new(&db, &path)?;
            assert_eq!(first.slot, Some(0));
            assert_eq!(second.slot, Some(1));
            assert_eq!(Editor::new(&other, &other_path)?.slot, Some(0));
            let update = json!({
                "to":"ana@example.org", "cc":"juan@example.org", "bcc":"privado@example.org",
                "subject":"Mañana", "body":"Hola", "html":"<b>Hola</b>",
                "password":"never-save", "queue":true, "send":true,
                "paths":["/private/file"], "parts":["/private/file"]
            });
            first.write(&db, "message-id", &update)?;
            second.write(&db, "", &json!({"body":"Otro texto", "parts":[]}))?;
            assert!(Editor::lock(&path, 0)?.is_none());
            assert!(other.pending_compositions()?.is_empty());
            second.discard(&db)?;
            assert_eq!(db.pending_compositions()?, [0]);
        }
        {
            let db = Store::open(&path)?;
            // A postponed copy is never overwritten by a new editor.
            assert_eq!(Editor::new(&db, &path)?.slot, Some(1));
            let mut first = Editor::lock(&path, 0)?.unwrap();
            let raw = db.setting(&Store::compose_key(0))?;
            assert!(!raw.contains("never-save") && !raw.contains("/private"));
            let data: Value = serde_json::from_str(&raw)?;
            for field in ["queue", "send", "password", "paths"] {
                assert!(data.get(field).is_none());
            }
            let m = first.restore(&db, &data)?;
            assert_eq!(m.to, "ana@example.org");
            assert_eq!(m.cc, "juan@example.org");
            assert_eq!(m.bcc, "privado@example.org");
            assert_eq!(m.subject, "Mañana");
            assert_eq!(m.body, "Hola");
            assert_eq!(m.html.as_deref(), Some("<b>Hola</b>"));
            assert_eq!(m.parent, "message-id");
            assert!(first.missing && m.files.is_empty());
            assert!(db.list("drafts", "", 0)?.is_empty());
            assert!(db.list("outbox", "", 0)?.is_empty());
            let data = Outgoing::new(&m)?;
            let id = db.save_composed(data.local(), "drafts", None, first.slot)?;
            assert!(db.pending_compositions()?.is_empty());
            let delivery = Delivery::lock(&path)?;
            delivery.start(&db, id)?;
        }
        {
            let db = Store::open(&path)?;
            assert!(db.pending_compositions()?.is_empty());
            assert_eq!(db.list("outbox", "", 0)?[0].folder, "sending");
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn edit_recovers_only_retained_original_parts_and_survives_failed_commit() -> Result<()> {
        let db = Store::open(Path::new(":memory:"))?;
        let original = Mail {
            body: "Texto".into(),
            files: vec![
                Attachment {
                    name: "removed.txt".into(),
                    data: b"removed".to_vec(),
                },
                Attachment {
                    name: "retained.txt".into(),
                    data: b"retained".to_vec(),
                },
            ],
            ..Mail::default()
        };
        let original_id = db.save(Outgoing::new(&original)?.local(), "outbox", None)?;
        let editor = Editor {
            slot: Some(0),
            draft: Some(original_id),
            origins: vec![Some(0), Some(1), None],
            ..Editor::default()
        };
        editor.write(&db, "", &json!({"body":"Cambios", "parts":[1,2,null]}))?;
        let saved = db.setting(&Store::compose_key(0))?;
        let mut recovered = Editor {
            slot: Some(0),
            ..Editor::default()
        };
        let m = recovered.restore(&db, &serde_json::from_str(&saved)?)?;
        assert_eq!(m.files.len(), 1);
        assert_eq!(m.files[0].data, b"retained");
        assert_eq!(recovered.origins, [Some(1)]);
        assert!(recovered.missing);
        let duplicate = b"Subject: Duplicate\n\nbody";
        db.save(duplicate, "inbox", None)?;
        assert!(
            db.save_composed(duplicate, "drafts", recovered.draft, recovered.slot)
                .is_err()
        );
        assert_eq!(db.setting(&Store::compose_key(0))?, saved);
        assert_eq!(db.list("outbox", "", 0)?[0].id, original_id);
        let raw = Outgoing::new(&m)?;
        db.save_composed(raw.local(), "drafts", recovered.draft, recovered.slot)?;
        assert!(db.pending_compositions()?.is_empty());
        assert!(db.list("outbox", "", 0)?.is_empty());
        assert_eq!(db.list("drafts", "", 0)?.len(), 1);
        let mut stale = Editor::default();
        let copy = stale.restore(&db, &serde_json::from_str(&saved)?)?;
        assert!(stale.stale && stale.missing && stale.draft.is_none());
        assert_eq!(copy.body, "Cambios");
        assert!(copy.files.is_empty());
        Ok(())
    }
}

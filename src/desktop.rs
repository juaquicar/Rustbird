#[path = "autosave.rs"]
mod autosave;
#[path = "batch.rs"]
mod batch;
#[path = "receiving.rs"]
mod receiving;
#[path = "session.rs"]
mod session;
use receiving::Background;
use rustbird::{
    Result, agenda, contacts,
    mail::{self, Attachment, Mail},
    outbox::Delivery,
    profiles::Profiles,
    store::{Item, PAGE, Store, TAGS},
    transport::Account,
};
use serde_json::{Value, json};
use session::Session;
use std::{
    ffi::{CStr, CString, c_char},
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};
use time::OffsetDateTime;
use time::macros::format_description;

unsafe extern "C" {
    fn rustbird_ui(command: *const c_char, input: *const c_char) -> *const c_char;
}

// Qt retains the return string only until the next call. Stay on the main thread.
fn ui(cmd: &str, value: Value) -> Value {
    let cmd = CString::new(cmd).unwrap();
    let input = CString::new(value.to_string()).unwrap();
    let output = unsafe { CStr::from_ptr(rustbird_ui(cmd.as_ptr(), input.as_ptr())) };
    serde_json::from_slice(output.to_bytes()).expect("Invalid desktop event")
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn status(s: &str) {
    ui("status", json!({"text":s}));
}
fn error(s: &str) {
    ui("error", json!({"text":s}));
}
const FOLDERS: [(&str, &str); 8] = [
    ("inbox", "Recibidos"),
    ("starred", "Destacados"),
    ("outbox", "Salida"),
    ("sent", "Enviados"),
    ("drafts", "Borradores"),
    ("archive", "Archivo"),
    ("all", "Todos"),
    ("trash", "Papelera"),
];
fn display(s: &str) -> &str {
    let name = s.split('<').next().unwrap_or("").trim().trim_matches('"');
    if name.is_empty() {
        mail::address(s)
    } else {
        name
    }
}
fn subject(s: &str) -> &str {
    if s.is_empty() { "(Sin asunto)" } else { s }
}
fn local_date(ts: i64) -> Option<OffsetDateTime> {
    let d = OffsetDateTime::from_unix_timestamp(ts).ok()?;
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    let seconds: libc::time_t = ts;
    // localtime_r writes the timezone offset for this instant (including DST).
    let offset = unsafe {
        if libc::localtime_r(&seconds, local.as_mut_ptr()).is_null() {
            return None;
        }
        local.assume_init().tm_gmtoff
    };
    d.checked_to_offset(time::UtcOffset::from_whole_seconds(offset.try_into().ok()?).ok()?)
}
fn when(ts: i64, full: bool) -> String {
    if ts == -1 {
        return String::new();
    }
    let Some(d) = local_date(ts) else {
        return String::new();
    };
    let fmt = if full {
        format_description!("[day]/[month]/[year]  [hour]:[minute]")
    } else if local_date(OffsetDateTime::now_utc().unix_timestamp())
        .is_some_and(|today| d.date() == today.date())
    {
        format_description!("[hour]:[minute]")
    } else {
        format_description!("[day]/[month]/[year repr:last_two]")
    };
    d.format(fmt).unwrap_or_default()
}
fn files(m: &Mail) -> Vec<String> {
    m.files
        .iter()
        .map(|f| format!("{}  ·  {} bytes", f.name, f.data.len()))
        .collect()
}

struct App {
    db: Store,
    path: PathBuf,
    demo: bool,
    profiles: Option<Profiles>,
    profile_id: i64,
    global: bool,
    peers: receiving::Peers,
    last_peer: i64,
    background: Background,
    interactive: bool,
    folder: String,
    query: String,
    page: i64,
    selected: Option<Item>,
    job: Option<JoinHandle<Result<(String, bool)>>>,
}
impl App {
    fn account(&self) -> Result<Account> {
        let mut a = Account::load(&self.db)?;
        if let Some(session) = &self.background.session
            && session.valid_for(&a)
            && !session.expired()
            && session.matches(&self.db)?
        {
            a.password.clone_from(&session.account.password);
        }
        Ok(a)
    }
    fn show(&self, item: &Item) -> Result<()> {
        let (body, attachments) = self.db.preview(item)?;
        let mut actions = vec!["star", "toggle", "export"];
        match item.folder.as_str() {
            "drafts" | "outbox" => actions.push("edit"),
            "sending" => actions.push("resolve"),
            "trash" => actions.push("restore"),
            "inbox" => actions.push("archive"),
            "archive" => actions.push("restore"),
            _ => {}
        }
        if !matches!(item.folder.as_str(), "trash" | "sending") {
            actions.push("trash");
        }
        if !matches!(item.folder.as_str(), "drafts" | "outbox" | "sending") {
            actions.extend(["reply", "forward"]);
        }
        let from = display(&item.sender);
        let initials: String = from
            .split_whitespace()
            .take(2)
            .filter_map(|s| s.chars().next())
            .collect::<String>()
            .to_uppercase();
        let account = Account::load(&self.db)?;
        let linked = !account.imap.is_empty() && account.has_imap_link(&self.db, item.id);
        ui(
            "message",
            json!({"name":from,"initials":initials,"address":format!("{}  ·  Para {}",mail::address(&item.sender),item.recipient),
            "subject":subject(&item.subject),"date":when(item.date,true),"body":body,"files":attachments,
            "linked":linked,"star":item.starred,"read":item.read,"tags":item.tags,"html":item.html,"trash":item.folder=="trash","actions":actions}),
        );
        Ok(())
    }
    fn sort_key(&self) -> String {
        let name = if self.global {
            "all"
        } else if self.folder.starts_with("thread-") {
            "thread"
        } else {
            &self.folder
        };
        format!("sort/{name}")
    }
    fn refresh(&mut self, preferred: Option<i64>) -> Result<()> {
        let folder = if self.global {
            "all"
        } else {
            self.folder.as_str()
        };
        let mut sort = self.db.setting(&self.sort_key())?;
        if sort.is_empty() {
            sort = if folder.starts_with("thread-") {
                "oldest"
            } else {
                "recent"
            }
            .into();
        }
        let mut rows = self.db.ordered(folder, &self.query, self.page, &sort)?;
        if rows.is_empty() && self.page > 0 {
            self.page = 0;
            rows = self.db.ordered(folder, &self.query, 0, &sort)?;
        }
        let more = rows.len() > PAGE as usize;
        rows.truncate(PAGE as usize);
        let selected = rows
            .iter()
            .find(|r| Some(r.id) == preferred)
            .or_else(|| rows.first());
        let mut folders = self.db.folders()?;
        // Keep the server tree above potentially long lists of imported folders.
        folders.sort_by_key(|(key, _)| !key.starts_with("local-imap-"));
        let configured = Account::load(&self.db)?;
        let missing_imap = !self.demo
            && configured.uses_imap()
            && !self.db.has_server_folders(&configured.imap)?;
        let title = FOLDERS
            .iter()
            .find(|(k, _)| *k == folder)
            .map(|p| p.1)
            .or_else(|| {
                folders
                    .iter()
                    .find(|(k, _)| k == folder)
                    .and_then(|(_, name)| name.rsplit('/').next())
            })
            .unwrap_or(if folder.starts_with("single-") {
                "Bandeja unificada"
            } else if folder.starts_with("thread-") {
                "Conversación"
            } else {
                "Carpeta"
            });
        let items:Vec<_>=rows.iter().map(|i|{
            let person=if matches!(i.folder.as_str(),"sent"|"drafts"|"outbox"|"sending"){&i.recipient}else{&i.sender};
            json!({"id":i.id,"name":display(person),"date":when(i.date,false),"subject":subject(&i.subject),"preview":i.preview,"uncertain":i.folder=="sending",
                   "read":i.read,"star":i.starred,"file":i.attached,"tags":i.tags})
        }).collect();
        let count = self.db.unread()?;
        let stats = if self.query.is_empty()
            && !folder.starts_with("thread-")
            && !folder.starts_with("single-")
        {
            let (total, unread) = self.db.folder_stats(folder)?;
            format!("{total} mensajes  ·  {unread} sin leer")
        } else {
            format!("{count} sin leer en Recibidos")
        };
        let addr = self.db.setting("email")?;
        let account = if self.demo {
            "Demo · sin conexión"
        } else if addr.is_empty() {
            "Correo local"
        } else {
            &addr
        };
        let accounts = self
            .profiles
            .as_ref()
            .map(Profiles::list)
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .map(|(id, name)| {
                (
                    id,
                    if name.is_empty() {
                        "Correo local".into()
                    } else {
                        name
                    },
                )
            })
            .collect::<Vec<_>>();
        let inbox = folder == "inbox" && self.query.is_empty();
        let (empty, hint) = if !self.query.is_empty() {
            (
                "Sin coincidencias",
                "Cambia las palabras o desactiva un filtro.",
            )
        } else if inbox && addr.is_empty() {
            (
                "Bienvenido a Rustbird",
                "Configura tu correo o abre una copia de tus mensajes en formato EML o mbox.",
            )
        } else if inbox {
            (
                "Bandeja vacía",
                "Pulsa F5 para recibir el correo de tu cuenta.",
            )
        } else {
            (
                "Este buzón está vacío",
                "Aquí aparecerán los mensajes de esta categoría.",
            )
        };
        let first = self.page * PAGE;
        let page = if rows.is_empty() {
            "0 mensajes".into()
        } else {
            format!("Mensajes {}–{}", first + 1, first + rows.len() as i64)
        };
        ui(
            "list",
            json!({"title":title,"folders":folders,"key":folder,"rows":items,"account":account,"accounts":accounts,"active":self.profile_id,
            "missingImap":missing_imap, "summary":format!("{account}    ·    {stats}"),
            "color":self.db.setting("account_color")?,"startup":self.db.startup_folder(&FOLDERS)?,"sort":sort,
            "count":if count==0{String::new()}else{count.to_string()},"prev":self.page>0,"next":more,"page":page,
            "selected":selected.map(|i|i.id),"keep":preferred.is_some(),"empty":empty,"hint":hint,
            "import":inbox,"setup":inbox && addr.is_empty() && !self.demo}),
        );
        self.selected = selected.cloned();
        if let Some(item) = selected {
            self.show(item)?;
        }
        Ok(())
    }
    fn delivery(&mut self) -> Result<()> {
        let a = self.account()?;
        if a.imap.is_empty() || self.demo {
            return Err("Configura antes un servidor de correo entrante".into());
        }
        let folders = self.db.server_folders(&a.imap)?;
        let result = ui(
            "delivery",
            json!({
                "email":a.email, "folders":folders, "imap":a.uses_imap(),
                "minutes":self.db.setting("interval")?.parse::<i64>().unwrap_or(0),
                "remember":!self.db.setting("secret_slot")?.is_empty(),
                "parallel":self.db.setting("parallel")?=="1",
                "all_folders":self.db.setting("all_folders")?=="1",
                "idle":self.db.setting("idle")?=="1",
                "bidirectional":self.db.setting("bidirectional")?=="1",
                "alerts":self.db.setting("alerts")?=="1",
                "sent":self.db.setting("sent_folder")?
            }),
        );
        if let Some(minutes) = result["minutes"].as_i64() {
            let sent = text(&result, "sent");
            if !matches!(minutes, 0 | 5 | 10 | 15 | 30 | 60)
                || (!sent.is_empty() && !folders.iter().any(|(key, _)| key == sent))
            {
                return Err("Opciones de correo no válidas".into());
            }
            self.db.configure(&[
                ("interval", &minutes.to_string()),
                ("alerts", if result["alerts"] == true { "1" } else { "0" }),
                ("sent_folder", sent),
                (
                    "parallel",
                    if result["parallel"] == true && !self.db.setting("secret_slot")?.is_empty() {
                        "1"
                    } else {
                        "0"
                    },
                ),
                (
                    "all_folders",
                    if a.uses_imap() && result["all_folders"] == true {
                        "1"
                    } else {
                        "0"
                    },
                ),
                (
                    "idle",
                    if a.uses_imap() && result["idle"] == true {
                        "1"
                    } else {
                        "0"
                    },
                ),
                (
                    "bidirectional",
                    if a.uses_imap() && result["bidirectional"] == true {
                        "1"
                    } else {
                        "0"
                    },
                ),
            ])?;
            self.background.reset_preferences();
            self.schedule()?;
            status("Opciones de correo guardadas");
        }
        Ok(())
    }
    fn switch(&mut self, id: i64) -> Result<()> {
        let profiles = self.profiles.as_ref().ok_or("Perfil temporal")?;
        let (path, db) = profiles.select(id)?;
        let changed = id != self.profile_id;
        let old_db = std::mem::replace(&mut self.db, db);
        let old_path = std::mem::replace(&mut self.path, path);
        if changed {
            self.park(old_path, old_db);
        }
        self.profile_id = id;
        if changed {
            self.restore_session()?;
            if self.interactive {
                agenda::refresh_reminders(&self.db, ui)?;
            }
        }
        self.folder = self.db.startup_folder(&FOLDERS)?;
        self.global = false;
        self.page = 0;
        self.query.clear();
        self.selected = None;
        ui("clear-filter", json!({}));
        self.refresh(None)?;
        if changed {
            if let Err(e) = self.preview_folder() {
                status(&e.to_string());
            }
            self.recover_compositions();
        }
        Ok(())
    }
    fn settings(&mut self, add: bool) -> Result<bool> {
        let profiles = self
            .profiles
            .as_ref()
            .ok_or("Abre Rustbird sin --demo para configurar tu cuenta")?;
        let adding = add && !(self.profile_id == 0 && self.db.setting("email")?.is_empty());
        let previous = if adding {
            None
        } else {
            Some(Session::configuration(&self.db)?)
        };
        let mut fields = previous.as_ref().map(Session::fields).unwrap_or(json!({}));
        fields["new"] = json!(text(&fields, "email").is_empty());
        loop {
            let v = ui("settings", fields.clone());
            if v["email"].is_null() {
                return Ok(false);
            }
            for key in [
                "email",
                "imap",
                "smtp",
                "oauth",
                "provider",
                "client_id",
                "remember",
            ] {
                fields[key] = v[key].clone();
            }
            let save = || -> Result<Option<(i64, Session)>> {
                let mut s = Session::from_form(&v)?;
                if !s.authorize(true)? {
                    return Ok(None);
                }
                let id = if adding {
                    profiles.add(&s.account)?
                } else {
                    profiles.save(self.profile_id, &self.db, &s.account)?;
                    self.profile_id
                };
                Ok(Some((id, s)))
            };
            match save() {
                Ok(Some((id, mut s))) => {
                    if adding {
                        self.switch(id)?;
                    }
                    self.background = Background::default();
                    let stored = s.persist(&self.db, v["remember"] == true, previous.as_ref());
                    let list = s.account.uses_imap() && !s.account.password.is_empty();
                    self.background.session = Some(s);
                    self.schedule()?;
                    if list {
                        self.request_listing(true);
                    }
                    self.refresh(self.selected.as_ref().map(|i| i.id))?;
                    if let Err(e) = stored {
                        error(&format!("Cuenta guardada. Comprueba el llavero · {e}"));
                    }
                    status(if list {
                        "Cuenta guardada. Buscando carpetas IMAP…"
                    } else {
                        "Cuenta guardada. Pulsa F5 para recibir correo."
                    });
                    return Ok(true);
                }
                Ok(None) => return Ok(false),
                Err(e) => error(&e.to_string()),
            }
        }
    }
    fn identify(&mut self) -> Result<()> {
        let mut session = Session::configuration(&self.db)?;
        if session.provider.is_empty() {
            let result = ui("auth", session.fields());
            if text(&result, "password").is_empty() {
                return Ok(());
            }
            session.account.password = text(&result, "password").to_owned();
            session.account.validate()?;
        } else {
            // The account dialog also lets a desktop client re-enter its secret.
            self.settings(false)?;
            return Ok(());
        }
        if let Err(e) = session.update_vault() {
            error(&e.to_string());
        }
        self.background = Background::default();
        self.background.session = Some(session);
        self.schedule()
    }
    fn compose(&mut self, cmd: &str, initial: Mail) -> Result<()> {
        let editor = autosave::Editor::new(&self.db, &self.path)?;
        self.compose_editor(cmd, initial, editor)
    }
    fn compose_editor(
        &mut self,
        cmd: &str,
        initial: Mail,
        mut editor: autosave::Editor,
    ) -> Result<()> {
        let recovering = cmd == "recover";
        let mut a = self.account()?;
        let mut m = Mail {
            sender: a.email.clone(),
            ..initial
        };
        if !recovering && cmd != "compose" {
            let Some(item) = &self.selected else {
                return Ok(());
            };
            if cmd != "edit" && matches!(item.folder.as_str(), "drafts" | "outbox" | "sending") {
                return Ok(());
            }
            let original = self.db.get(item.id)?;
            match cmd {
                "edit" if matches!(item.folder.as_str(), "drafts" | "outbox") => {
                    m = original;
                    m.sender = a.email.clone();
                    editor.draft = Some(item.id);
                    editor.origins = (0..m.files.len()).map(Some).collect();
                }
                "reply" | "reply-all" => {
                    m.to = mail::address(if original.reply_to.is_empty() {
                        &original.sender
                    } else {
                        &original.reply_to
                    })
                    .to_owned();
                    if cmd == "reply-all" {
                        (m.to, m.cc) = mail::reply_all(&original, &a.email)?;
                    }
                    m.subject = if original.subject.to_lowercase().starts_with("re:") {
                        original.subject
                    } else {
                        format!("Re: {}", original.subject)
                    };
                    m.parent = original.message_id;
                    m.body = format!(
                        "\n\n{} escribió:\n> {}",
                        original.sender,
                        original.body.replace('\n', "\n> ")
                    );
                }
                "forward" => {
                    m.subject = format!("Fwd: {}", original.subject);
                    m.body = format!(
                        "\n\n----- Mensaje reenviado -----\nDe: {}\n\n{}",
                        original.sender, original.body
                    );
                    m.files = original.files;
                }
                _ => return Ok(()),
            }
        }
        if !recovering && cmd != "edit" {
            let signature = self.db.setting("signature")?;
            if !signature.is_empty() {
                let at = if cmd == "compose" { m.body.len() } else { 0 };
                m.body.insert_str(at, &format!("\n\n-- \n{signature}"));
            }
        }
        let suggestions = contacts::suggestions(&self.db)?;
        // Recovery can only produce a local draft. A subsequent, explicit
        // edit is required to send, with the usual delivery checks.
        let ready = !recovering && !self.demo && !a.email.is_empty() && !a.smtp.is_empty();
        let mut modified = recovering;
        let (raw, draft_id, send, queued) = loop {
            let from = if recovering {
                if a.email.is_empty() {
                    "Borrador local"
                } else {
                    &a.email
                }
            } else if self.demo {
                "Demo local"
            } else if !ready {
                "Borrador local · configura SMTP en Mi cuenta para enviar"
            } else {
                &a.email
            };
            let v = editor.dialog(
                &self.db,
                &m.parent,
                json!({"email":from,"suggestions":suggestions,"to":m.to,"cc":m.cc,"bcc":m.bcc,
                    "subject":m.subject,"body":m.body,"html":m.html,"files":files(&m),
                    "send":ready,"login":a.password.is_empty() && ready,
                    "modified":modified,"recover":recovering,"missing":editor.missing,"stale":editor.stale}),
            );
            if v["discard"] == true {
                editor.discard(&self.db)?;
                return Ok(());
            }
            let Some(paths) = v["paths"].as_array() else {
                return Ok(());
            };
            modified = true;
            let send = ready && v["send"] == true;
            let queue = !recovering && v["queue"] == true;
            m.to = text(&v, "to").to_owned();
            m.cc = text(&v, "cc").to_owned();
            m.bcc = text(&v, "bcc").to_owned();
            m.subject = text(&v, "subject").to_owned();
            m.body = text(&v, "body").to_owned();
            m.html = match text(&v, "html") {
                "" => None,
                s => Some(s.to_owned()),
            };
            if send {
                self.renew()?;
            }
            a = self.account()?;
            let result = (|| -> Result<mail::Outgoing> {
                let mut attachments = Vec::new();
                let mut origins = Vec::new();
                let mut left: usize = 24 * 1024 * 1024;
                for path in paths {
                    let file = if let Some(index) = path.as_u64() {
                        origins.push(editor.origins.get(index as usize).copied().flatten());
                        m.files
                            .get(index as usize)
                            .ok_or("No se encuentra el adjunto")?
                            .clone()
                    } else {
                        origins.push(None);
                        let p = Path::new(path.as_str().ok_or("Ruta inválida")?);
                        let file = File::open(p)?;
                        if !file.metadata()?.is_file() {
                            return Err("Selecciona un archivo normal".into());
                        }
                        let mut data = Vec::new();
                        file.take(left as u64 + 1).read_to_end(&mut data)?;
                        Attachment {
                            name: p
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                            data,
                        }
                    };
                    left = left
                        .checked_sub(file.data.len())
                        .ok_or("Los adjuntos superan 24 MiB")?;
                    attachments.push(file);
                }
                m.files = attachments;
                editor.origins = origins;
                let data = mail::Outgoing::new(&m)?;
                if send || queue {
                    data.recipients()?;
                }
                Ok(data)
            })();
            match result {
                Err(e) => error(&e.to_string()),
                Ok(_) if send && a.password.is_empty() => {
                    if let Err(e) = self.identify() {
                        error(&e.to_string());
                    }
                    a = self.account()?;
                    // Return to composition for a final check after authentication.
                }
                Ok(data) => match self.db.save_composed(
                    data.local(),
                    if queue { "outbox" } else { "drafts" },
                    editor.draft,
                    editor.slot,
                ) {
                    Err(e) => error(&e.to_string()),
                    Ok(id) => {
                        break (data, id, send, queue);
                    }
                },
            }
        };
        if send {
            let path = self.path.clone();
            let sent = self.db.setting("sent_folder")?;
            let wire=self.db.wire_name(&a.imap,&sent).map_err(|e|format!("Mensaje guardado en Borradores. Revisa las opciones de la copia IMAP antes de enviar ({e})"))?;
            let lease = Delivery::lock(&path)?;
            lease.start(&self.db, draft_id)?;
            status("Enviando por SMTP…");
            self.job = Some(thread::spawn(move || {
                a.send(&raw).map_err(|e|format!("{e}\n\nEl mensaje queda en Salida. Comprueba la entrega antes de volver a intentarlo."))?;
                Store::open(&path)
                    .and_then(|db| lease.resolve(&db, draft_id, true))
                    .map_err(|e| {
                        format!("Enviado. No vuelvas a enviar. Falló la copia local ({e})")
                    })?;
                if let Some(wire) = wire {
                    a.append_sent(&wire, &raw)?;
                    return Ok(("Mensaje aceptado por SMTP y copiado en IMAP".into(), false));
                }
                Ok(("Correo aceptado por el servidor SMTP".into(), false))
            }));
        } else if queued {
            status("Guardado en Salida. Ábrelo para confirmar el envío cuando quieras.");
        } else {
            status("Borrador guardado en este equipo");
        }
        self.refresh(self.selected.as_ref().map(|i| i.id))
    }
    fn unified(&mut self) -> Result<()> {
        let mut query = String::new();
        let mut page = 0usize;
        loop {
            let inbox = self
                .profiles
                .as_ref()
                .ok_or("Abre tu perfil habitual para ver las cuentas")?
                .unified(&query, page)?;
            if page > 0 && inbox.rows.is_empty() {
                page = page.saturating_sub(1);
                continue;
            }
            let rows = inbox
                .rows
                .iter()
                .map(|r| {
                    json!({
                        "account":if r.address.is_empty(){"Correo local"}else{&r.address},
                        "sender":display(&r.item.sender),"subject":subject(&r.item.subject),
                        "date":when(r.item.date,true),"read":r.item.read,"star":r.item.starred,
                        "preview":r.item.preview
                    })
                })
                .collect::<Vec<_>>();
            let answer = ui(
                "unified",
                json!({"rows":rows,"query":query,"page":page,"next":inbox.more,"unavailable":inbox.unavailable}),
            );
            match text(&answer, "cmd") {
                "receive" => {
                    self.check_profiles()?;
                    page = 0;
                }
                "search" => {
                    query = text(&answer, "query").trim().to_owned();
                    page = 0;
                }
                "prev" => page = page.saturating_sub(1),
                "next" if inbox.more => page += 1,
                "open" => {
                    let index = answer["index"].as_u64().ok_or("Selecciona un mensaje")? as usize;
                    let row = inbox.rows.get(index).ok_or("Mensaje no disponible")?;
                    let id = row.item.id;
                    let profile = row.profile;
                    if profile != self.profile_id {
                        self.switch(profile)?;
                    }
                    self.query.clear();
                    self.global = false;
                    self.page = 0;
                    self.folder = format!("single-{id}");
                    ui("clear-filter", json!({}));
                    self.db.action(id, "read")?;
                    self.refresh(Some(id))?;
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }
    fn event(&mut self, v: Value) -> Result<bool> {
        let cmd = text(&v, "cmd");
        if cmd == "poll" {
            return Ok(true);
        }
        if cmd == "tick" {
            if v["profile"].as_i64() == Some(self.profile_id) {
                self.background_event()?;
            }
            return Ok(true);
        }
        if (self.job.is_some()
            || (self.background.busy()
                && !(cmd == "close"
                    || self.background.persistent() && matches!(cmd, "switch" | "sync-status"))))
            && !matches!(
                cmd,
                "select" | "prev" | "next" | "filter" | "folder" | "download" | "export"
            )
        {
            status("Espera a que termine la operación en curso…");
            return Ok(true);
        }
        let mut keep = None;
        if self.job.is_none() {
            status("");
        }
        match cmd {
            "close" => return Ok(false),
            "folder" => {
                self.global = false;
                self.folder = text(&v, "key").to_owned();
                self.query.clear();
                self.page = 0;
                self.preview_folder()?;
            }
            "filter" => {
                self.global = v["global"] == true;
                let mut q = text(&v, "q").trim().to_owned();
                if v["unread"] == true {
                    q.push_str(" es:pendiente")
                }
                if v["file"] == true {
                    q.push_str(" con:adjunto")
                }
                if v["starred"] == true {
                    q.push_str(" es:destacado");
                }
                self.query = q.to_lowercase();
                self.page = 0;
            }
            "set-startup" => {
                let folder = if self.global {
                    "all"
                } else {
                    self.folder.as_str()
                };
                if folder.starts_with("thread-") || folder.starts_with("single-") {
                    return Err("Selecciona una carpeta fuera de la conversación".into());
                }
                self.db.configure(&[("startup_folder", folder)])?;
                keep = self.selected.as_ref().map(|m| m.id);
                status("Carpeta de inicio guardada para esta cuenta");
            }
            "read-subtree" => {
                let path = text(&v, "path");
                if ui("confirm-read", json!({"path":path}))["ok"] != true {
                    return Ok(true);
                }
                let count = self.db.read_subtree(path)?;
                keep = self.selected.as_ref().map(|m| m.id);
                status(&format!(
                    "{count} mensajes marcados como leídos en este equipo"
                ));
            }
            "account-color" => {
                let color = text(&v, "color");
                if !color.is_empty()
                    && !(color.len() == 7
                        && color.starts_with('#')
                        && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
                {
                    return Err("Color no válido".into());
                }
                self.db.configure(&[("account_color", color)])?;
                keep = self.selected.as_ref().map(|m| m.id);
            }
            "sort" => {
                self.db
                    .configure(&[(&self.sort_key(), text(&v, "order"))])?;
                self.page = 0;
            }
            "feeds" => {
                if self.demo {
                    return Err("Abre el perfil normal para suscribirte a una fuente".into());
                }
                if let Some(key) = rustbird::feeds::run(&self.db, ui)? {
                    self.folder = key;
                    self.page = 0;
                    self.global = false;
                    self.query.clear();
                    ui("clear-filter", json!({}));
                } else {
                    keep = self.selected.as_ref().map(|m| m.id);
                }
            }
            "saved" => {
                let Some((q, global)) =
                    rustbird::saved::run(&self.db, ui, &self.query, self.global)?
                else {
                    return Ok(true);
                };
                self.page = 0;
                self.global = global;
                self.query = q.to_lowercase();
                ui("apply-filter", json!({"q":q,"global":global}));
            }
            "resolve" => {
                let Some(item) = &self.selected else {
                    return Ok(true);
                };
                if item.folder != "sending" {
                    return Ok(true);
                }
                let lease = Delivery::lock(&self.path)?;
                let result = ui("resolve", json!({"subject":item.subject}));
                let Some(accepted) = result["accepted"].as_bool() else {
                    return Ok(true);
                };
                lease.resolve(&self.db, item.id, accepted)?;
                status(if accepted {
                    "Movido a Enviados"
                } else {
                    "Recuperado en Borradores"
                });
            }
            "backup" => {
                if !self.interactive {
                    return Err("Abre el perfil normal para hacer una copia".into());
                }
                let path = ui("backup", json!({}));
                if let Some(dest) = path["path"].as_str().filter(|p| !p.is_empty()) {
                    let root = self.path.with_file_name("mail.sqlite3");
                    let dir = PathBuf::from(dest);
                    status("Creando copia de seguridad…");
                    self.job = Some(thread::spawn(move || {
                        let count = rustbird::backup::create(&root, &dir)?;
                        Ok((
                            format!("Copia verificada de {count} buzones en {}", dir.display()),
                            false,
                        ))
                    }));
                }
                return Ok(true);
            }
            "google-contacts" | "google-calendar" => {
                if !self.interactive {
                    return Err("Abre el perfil normal para conectar Google".into());
                }
                let calendar = cmd == "google-calendar";
                let sync = rustbird::dav::google::run(&self.db, calendar, ui);
                if calendar {
                    agenda::refresh_reminders(&self.db, ui)?;
                }
                sync?;
                return Ok(true);
            }
            "carddav" | "caldav" => {
                if !self.interactive {
                    return Err("Abre el perfil normal para conectar una colección DAV".into());
                }
                let calendar = cmd == "caldav";
                let sync = rustbird::dav::run(&self.db, calendar, ui);
                if calendar {
                    agenda::refresh_reminders(&self.db, ui)?;
                }
                sync?;
                return Ok(true);
            }
            "sync-status" => {
                self.sync_status()?;
                return Ok(true);
            }
            "delivery" => {
                self.delivery()?;
                return Ok(true);
            }
            "forget" => {
                let old = Session::configuration(&self.db)?;
                old.clear()?;
                self.db
                    .configure(&[("secret_slot", ""), ("parallel", "0")])?;

                self.background = Background::default();
                self.schedule()?;
                status("Sesión cerrada y credenciales locales olvidadas");
                return Ok(true);
            }
            "signature" => {
                let result = ui(
                    "signature",
                    json!({"signature":self.db.setting("signature")?}),
                );
                if let Some(signature) = result["signature"].as_str() {
                    if signature.len() > 8192 {
                        return Err("La firma supera 8 KiB".into());
                    }
                    self.db.configure(&[("signature", signature)])?;
                    status("Firma guardada para esta cuenta");
                }
                return Ok(true);
            }
            "rules" => {
                rustbird::rules::run(&self.db, ui)?;
                return Ok(true);
            }
            "thread" => {
                let Some(item) = &self.selected else {
                    return Ok(true);
                };
                if item.folder == "trash" {
                    return Ok(true);
                }
                keep = Some(item.id);
                self.folder = format!("thread-{}", item.id);
                self.global = false;
                self.page = 0;
                self.query.clear();
                ui("clear-filter", json!({}));
            }
            "new-folder" => {
                let name = ui("new-folder", json!({}));
                if name["name"].is_null() {
                    return Ok(true);
                }
                self.folder = self.db.ensure_folder(text(&name, "name"))?;
                self.page = 0;
                self.global = false;
                self.query.clear();
                ui("clear-filter", json!({}));
            }
            "bulk" => {
                let ids: Vec<i64> = v["ids"]
                    .as_array()
                    .ok_or("Falta selección")?
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect();
                match text(&v, "operation") {
                    "tag" => self.db.set_tag(
                        &ids,
                        v["target"].as_str().ok_or("Falta etiqueta")?.parse()?,
                        v["enabled"] == true,
                    )?,
                    "move" => self.db.move_messages(&ids, text(&v, "target"))?,
                    op => self.db.bulk(&ids, op)?,
                }
                keep = ids.first().copied();
            }
            "prev" => self.page = (self.page - 1).max(0),
            "next" => self.page += 1,
            "calendar" | "tasks" => {
                agenda::run(&self.db, ui, cmd == "tasks")?;
                return Ok(true);
            }
            "contacts" | "contact-from" => {
                let to = if cmd == "contact-from"
                    && let Some(item) = &self.selected
                {
                    contacts::run_for(
                        &self.db,
                        ui,
                        display(&item.sender),
                        mail::address(&item.sender),
                    )?
                } else {
                    contacts::run(&self.db, ui)?
                };
                if let Some(to) = to {
                    self.compose(
                        "compose",
                        Mail {
                            to,
                            ..Mail::default()
                        },
                    )?;
                }
                return Ok(true);
            }
            "check-profiles" => {
                self.check_profiles()?;
                return Ok(true);
            }
            "unified" => {
                self.unified()?;
                return Ok(true);
            }
            "switch" => {
                self.switch(v["profile"].as_i64().ok_or("Cuenta inválida")?)?;
                return Ok(true);
            }
            "settings" | "add-account" => {
                self.settings(cmd == "add-account")?;
                return Ok(true);
            }
            "select" => {
                keep = v["id"].as_i64();
                if let Some(id) = keep
                    && self.job.is_none()
                    && !self.query.contains("es:pendiente")
                    && !self.query.contains("is:unread")
                {
                    self.db.action(id, "read")?;
                }
            }
            "source" => {
                if let Some(item) = &self.selected {
                    let bytes = self.db.raw(item.id)?;
                    let end = bytes.len().min(1024 * 1024);
                    let source = String::from_utf8_lossy(&bytes[..end]);
                    ui(
                        "source",
                        json!({"subject":item.subject,"source":source,"truncated":bytes.len()>end}),
                    );
                }
                return Ok(true);
            }
            "print" => {
                if let Some(item) = &self.selected {
                    let m = self.db.get(item.id)?;
                    let header = format!(
                        "{}\nDe  {}\nPara  {}\nCc  {}\n{}\n\n",
                        subject(&m.subject),
                        m.sender,
                        m.to,
                        m.cc,
                        when(item.date, true)
                    );
                    ui("print", json!({"text":header+&m.body}));
                }
                return Ok(true);
            }
            "html" => {
                if let Some(item) = &self.selected {
                    match self.db.get(item.id)?.html {
                        Some(html) if html.len() <= 1024 * 1024 => {
                            ui("html", json!({"subject":item.subject,"html":html}));
                        }
                        Some(_) => status("El HTML supera 1 MiB. Se mantiene la vista de texto."),
                        None => status("El mensaje solo contiene texto sin formato."),
                    }
                }
                return Ok(true);
            }
            "compose" | "edit" | "reply" | "reply-all" | "forward" => {
                self.compose(cmd, Mail::default())?;
                return Ok(true);
            }
            "history" | "check-folders" | "sync" | "older" | "remote" | "push-flags"
            | "pull-flags" | "remote-move" | "remote-trash" | "remote-create" | "remote-rename"
            | "reconcile" => {
                if self.demo {
                    return Err("La demostración funciona sin conexión".into());
                }
                self.renew()?;
                if self.account()?.password.is_empty() && !self.settings(false)? {
                    return Ok(true);
                }
                if self.account()?.password.is_empty() {
                    return Ok(true);
                }
                if cmd == "history" {
                    self.history()?;
                    return Ok(true);
                }
                if cmd == "check-folders" {
                    self.check_folders()?;
                    return Ok(true);
                }
                let a = self.account()?;
                let path = self.path.clone();
                if matches!(
                    cmd,
                    "remote-move"
                        | "remote-trash"
                        | "remote-create"
                        | "remote-rename"
                        | "reconcile"
                ) {
                    if !a.uses_imap() {
                        return Err("Esta operación requiere IMAP".into());
                    }
                    let ids: Vec<i64> = v["ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                        .collect();
                    if matches!(cmd, "remote-move" | "remote-trash")
                        && (ids.is_empty() || ids.iter().any(|id| !a.has_imap_link(&self.db, *id)))
                    {
                        return Err("Selecciona mensajes vinculados al mismo buzón IMAP".into());
                    }
                    let entries = self.db.server_folders(&a.imap)?;
                    let key = self.folder.clone();
                    let name = entries
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, n)| n.as_str());
                    if (cmd == "remote-rename" || (cmd == "reconcile" && key != "inbox"))
                        && name.is_none()
                    {
                        return Err("Selecciona primero una carpeta del servidor IMAP".into());
                    }
                    if cmd == "remote-trash" && entries.is_empty() {
                        return Err("Usa «Carpetas del servidor IMAP» para localizar la papelera del proveedor".into());
                    }
                    let answer = ui(
                        "server-action",
                        json!({"operation":cmd,"email":a.email,"trash":self.db.setting("remote_trash")?,"count":ids.len(),"folder":name.unwrap_or("Recibidos"),"folders":entries}),
                    );
                    if answer["ok"] != true {
                        return Ok(true);
                    }
                    let op = cmd.to_owned();
                    status("Actualizando el servidor IMAP…");
                    self.job = Some(thread::spawn(move || {
                        let db = Store::open(&path)?;
                        let info = match op.as_str() {
                            "remote-move" | "remote-trash" => {
                                let target = text(&answer, "destination");
                                if op == "remote-trash" && db.wire_name(&a.imap, target)?.is_none()
                                {
                                    return Err("Selecciona la papelera del proveedor".into());
                                }
                                let info = a.move_imap(&db, &ids, target)?;
                                if op == "remote-trash"
                                    && db.configure(&[("remote_trash", target)]).is_err()
                                {
                                    return Ok((
                                        format!("{info} · No se pudo recordar la carpeta"),
                                        false,
                                    ));
                                }
                                info
                            }
                            "remote-create" => a.create_imap_folder(&db, text(&answer, "name"))?,
                            "remote-rename" => {
                                a.rename_imap_folder(&db, &key, text(&answer, "name"))?
                            }
                            _ => a.reconcile_imap(&db, &key)?.to_string(),
                        };
                        Ok((info, false))
                    }));
                    return Ok(true);
                }
                if matches!(cmd, "push-flags" | "pull-flags") {
                    let Some(item) = &self.selected else {
                        return Ok(true);
                    };
                    let id = item.id;
                    let push = cmd == "push-flags";
                    if ui(
                        "flags",
                        json!({"subject":item.subject,"server":a.imap,"push":push}),
                    )["confirmed"]
                        != true
                    {
                        return Ok(true);
                    }
                    status("Consultando marcas del mensaje…");
                    self.job = Some(thread::spawn(move || {
                        let db = Store::open(&path)?;
                        if push {
                            a.push_flags(&db, id)?;
                            Ok(("Marcas actualizadas en el servidor IMAP".into(), false))
                        } else {
                            a.pull_flags(&db, id)?;
                            Ok(("Marcas locales actualizadas desde IMAP".into(), false))
                        }
                    }));
                    return Ok(true);
                }
                let older = cmd == "older";
                let discover = cmd == "remote";
                if a.uses_imap()
                    && (discover || cmd == "sync" && !self.db.has_server_folders(&a.imap)?)
                {
                    self.request_listing(!discover);
                }
                let folder = self.folder.clone();
                status(if discover {
                    "Buscando carpetas IMAP…"
                } else {
                    "Recibiendo correo…"
                });
                self.job = Some(thread::spawn(move || {
                    let db = Store::open(&path)?;
                    if discover {
                        return Ok((receiving::list_folders(&a, &db)?, false));
                    }
                    receiving::receive(&a, &db, &folder, older, false)
                }));
                return Ok(true);
            }
            "import" | "import-tree" => {
                let tree = cmd == "import-tree";
                let v = ui(cmd, json!({}));
                let file = PathBuf::from(text(&v, "path"));
                if file.as_os_str().is_empty() {
                    return Ok(true);
                }
                let import = move |db: &Store| {
                    if tree {
                        rustbird::migration::import_tree(db, &file)
                    } else {
                        db.import_file(&file)
                    }
                };
                if self.demo {
                    status(&import(&self.db)?.to_string());
                } else {
                    let path = self.path.clone();
                    status("Importando mensajes…");
                    self.job = Some(thread::spawn(move || {
                        Ok((import(&Store::open(&path)?)?.to_string(), false))
                    }));
                    return Ok(true);
                }
            }
            _ => {
                let Some(item) = &self.selected else {
                    return Ok(true);
                };
                if matches!(cmd, "download" | "export") {
                    let data = if cmd == "export" {
                        Attachment {
                            name: format!("mensaje-{}.eml", item.id),
                            data: self.db.raw(item.id)?,
                        }
                    } else {
                        let index = v["index"].as_u64().ok_or("Selecciona un archivo")?;
                        self.db
                            .get(item.id)?
                            .files
                            .into_iter()
                            .nth(index as usize)
                            .ok_or("Adjunto inexistente")?
                    };
                    let choice = ui("save", json!({"name":data.name}));
                    let path = text(&choice, "path");
                    if !path.is_empty() {
                        let mut file = OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .mode(0o600)
                            .open(path)?;
                        file.write_all(&data.data)?;
                        file.sync_all()?;
                        status("Archivo guardado");
                    }
                    return Ok(true);
                }
                keep = Some(item.id);
                let op = if cmd == "toggle" {
                    if item.read { "unread" } else { "read" }
                } else {
                    cmd
                };
                self.db.action(item.id, op)?;
            }
        }
        self.refresh(keep)?;
        Ok(true)
    }
}

pub fn run(
    db: Store,
    path: PathBuf,
    demo: bool,
    screenshot: Option<String>,
    initial: Option<Mail>,
) -> Result<()> {
    ui(
        "init",
        json!({"version":env!("CARGO_PKG_VERSION"),"style":include_str!("../ui/style.qss"),"logo":include_str!("../ui/rustbird.svg"),"folders":FOLDERS,"tags":TAGS}),
    );
    let profiles = if demo {
        None
    } else {
        Some(Profiles::open(&path)?)
    };
    let mut app = App {
        db,
        path,
        demo,
        profiles,
        profile_id: 0,
        global: false,
        peers: receiving::Peers::default(),
        last_peer: 0,
        background: Background::default(),
        interactive: !demo && screenshot.is_none(),
        folder: "inbox".into(),
        query: String::new(),
        page: 0,
        selected: None,
        job: None,
    };
    let id = app
        .profiles
        .as_ref()
        .map(Profiles::active)
        .transpose()?
        .unwrap_or(0);
    if id == 0 {
        app.folder = app.db.startup_folder(&FOLDERS)?;
        app.refresh(None)?;
        app.restore_session()?;
        if let Err(e) = app.preview_folder() {
            status(&e.to_string());
        }
    } else if let Err(e) = app.switch(id) {
        app.refresh(None)?;
        status(&format!("No se ha podido abrir la cuenta anterior ({e})"));
    }
    app.start_peers()?;
    if app.interactive && app.profile_id == 0 {
        agenda::refresh_reminders(&app.db, ui)?;
        app.recover_compositions();
    }
    if let Some(m) = initial {
        ui("show", json!({}));
        app.compose("compose", m)?;
    }
    if let Some(path) = screenshot {
        if ui("snapshot", json!({"path":path}))["ok"] != true {
            return Err("No se pudo guardar la captura".into());
        }
    } else {
        loop {
            if app.job.as_ref().is_some_and(JoinHandle::is_finished) {
                let job = app.job.take().unwrap();
                app.finished(job.join().map_err(|_| "La tarea se interrumpió")?)?;
            }
            let event = ui("event", json!({"poll":app.job.is_some()}));
            match app.event(event) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => error(&e.to_string()),
            }
        }
    }
    ui("quit", json!({}));
    Ok(())
}

#[cfg(test)]
#[path = "dav_e2e.rs"]
mod dav_e2e;

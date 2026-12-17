use rustbird::{
    Result,
    mail::{self, Attachment, Mail},
    store::{Item, PAGE, Store},
    transport::Account,
};
use serde_json::{Value, json};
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
const FOLDERS: [(&str, &str); 7] = [
    ("inbox", "Recibidos"),
    ("starred", "Destacados"),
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
fn when(ts: i64, full: bool) -> String {
    let Ok(d) = OffsetDateTime::from_unix_timestamp(ts) else {
        return String::new();
    };
    if ts == -1 {
        return String::new();
    }
    let fmt = if full {
        format_description!("[day]/[month]/[year]  [hour]:[minute] UTC")
    } else if d.date() == OffsetDateTime::now_utc().date() {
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
    password: String,
    folder: String,
    query: String,
    page: i64,
    selected: Option<Item>,
    job: Option<JoinHandle<Result<String>>>,
}
impl App {
    fn account(&self) -> Result<Account> {
        let mut a = Account::load(&self.db)?;
        a.password = self.password.clone();
        Ok(a)
    }
    fn show(&self, item: &Item) -> Result<()> {
        let (body, attachments) = self.db.preview(item)?;
        let mut actions = vec!["star", "toggle", "export"];
        match item.folder.as_str() {
            "drafts" => actions.push("edit"),
            "trash" => actions.push("restore"),
            "inbox" => actions.push("archive"),
            "archive" => actions.push("restore"),
            _ => {}
        }
        if item.folder != "trash" {
            actions.push("trash");
        }
        if item.folder != "drafts" {
            actions.extend(["reply", "forward"]);
        }
        let from = display(&item.sender);
        let initials: String = from
            .split_whitespace()
            .take(2)
            .filter_map(|s| s.chars().next())
            .collect::<String>()
            .to_uppercase();
        ui(
            "message",
            json!({"name":from,"initials":initials,"address":format!("{}  ·  Para {}",mail::address(&item.sender),item.recipient),
            "subject":subject(&item.subject),"date":when(item.date,true),"body":body,"files":attachments,
            "star":item.starred,"read":item.read,"actions":actions}),
        );
        Ok(())
    }
    fn refresh(&mut self, preferred: Option<i64>) -> Result<()> {
        let mut rows = self.db.list(&self.folder, &self.query, self.page)?;
        if rows.is_empty() && self.page > 0 {
            self.page = 0;
            rows = self.db.list(&self.folder, &self.query, 0)?;
        }
        let more = rows.len() > PAGE as usize;
        rows.truncate(PAGE as usize);
        let selected = rows
            .iter()
            .find(|r| Some(r.id) == preferred)
            .or_else(|| rows.first());
        let title = FOLDERS.iter().find(|(k, _)| *k == self.folder).unwrap().1;
        let items:Vec<_>=rows.iter().map(|i|{
            let person=if matches!(i.folder.as_str(),"sent"|"drafts"){&i.recipient}else{&i.sender};
            json!({"id":i.id,"name":display(person),"date":when(i.date,false),"subject":subject(&i.subject),"preview":i.preview,
                   "read":i.read,"star":i.starred,"file":i.attached})
        }).collect();
        let count = self.db.unread()?;
        let addr = self.db.setting("email")?;
        let account = if self.demo {
            "Demo · sin conexión"
        } else if addr.is_empty() {
            "Correo local"
        } else {
            &addr
        };
        let inbox = self.folder == "inbox" && self.query.is_empty();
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
            json!({"title":title,"key":self.folder,"rows":items,"account":account,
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
    fn settings(&mut self) -> Result<()> {
        if self.demo {
            return Err("Abre Rustbird sin --demo para configurar tu cuenta".into());
        }
        let a = self.account()?;
        let v = ui(
            "settings",
            json!({"email":a.email,"imap":a.imap,"smtp":a.smtp}),
        );
        if v["email"].is_null() {
            return Ok(());
        }
        let a = Account {
            email: text(&v, "email").into(),
            imap: text(&v, "imap").into(),
            smtp: text(&v, "smtp").into(),
            password: text(&v, "password").into(),
        };
        a.save(&self.db)?;
        self.password = a.password;
        self.refresh(self.selected.as_ref().map(|i| i.id))?;
        status("Cuenta guardada. Pulsa F5 para recibir correo.");
        Ok(())
    }
    fn compose(&mut self, cmd: &str) -> Result<()> {
        let a = self.account()?;
        let mut m = Mail {
            sender: a.email.clone(),
            ..Mail::default()
        };
        let mut draft = None;
        if cmd != "compose" {
            let Some(item) = &self.selected else {
                return Ok(());
            };
            let original = self.db.get(item.id)?;
            match cmd {
                "edit" if item.folder == "drafts" => {
                    m = original;
                    m.sender = a.email.clone();
                    draft = Some(item.id);
                }
                "reply" => {
                    m.to = mail::address(if original.reply_to.is_empty() {
                        &original.sender
                    } else {
                        &original.reply_to
                    })
                    .to_owned();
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
        let ready = !self.demo && !a.password.is_empty() && !a.smtp.is_empty();
        let (raw, draft_id, send) = loop {
            let from = if self.demo {
                "Demo local"
            } else if !ready {
                "Borrador local · configura SMTP en Mi cuenta para enviar"
            } else {
                &a.email
            };
            let v = ui(
                "compose",
                json!({"email":from,"to":m.to,"cc":m.cc,"bcc":m.bcc,"subject":m.subject,"body":m.body,"files":files(&m),"send":ready}),
            );
            let Some(paths) = v["paths"].as_array() else {
                return Ok(());
            };
            m.to = text(&v, "to").to_owned();
            m.cc = text(&v, "cc").to_owned();
            m.bcc = text(&v, "bcc").to_owned();
            m.subject = text(&v, "subject").to_owned();
            m.body = text(&v, "body").to_owned();
            let result = (|| -> Result<mail::Outgoing> {
                let mut attachments = Vec::new();
                let mut left: usize = 24 * 1024 * 1024;
                for path in paths {
                    let file = if let Some(index) = path.as_u64() {
                        m.files
                            .get(index as usize)
                            .ok_or("No se encuentra el adjunto")?
                            .clone()
                    } else {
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
                let data = mail::Outgoing::new(&m)?;
                if v["send"] == true {
                    data.recipients()?;
                }
                Ok(data)
            })();
            match result {
                Err(e) => error(&e.to_string()),
                Ok(data) => match self.db.save(data.local(), "drafts", draft) {
                    Err(e) => error(&e.to_string()),
                    Ok(id) => {
                        break (data, id, ready && v["send"] == true);
                    }
                },
            }
        };
        if send {
            let path = self.path.clone();
            status("Enviando por SMTP…");
            self.job = Some(thread::spawn(move || {
                a.send(&raw)?;
                Store::open(&path)
                    .and_then(|db| db.mark_sent(draft_id))
                    .map_err(|e| {
                        format!("Enviado. No vuelvas a enviar. Falló la copia local ({e})")
                    })?;
                Ok("Correo aceptado por el servidor SMTP".into())
            }));
        } else {
            status("Borrador guardado en este equipo");
        }
        self.refresh(self.selected.as_ref().map(|i| i.id))
    }
    fn event(&mut self, v: Value) -> Result<bool> {
        let cmd = text(&v, "cmd");
        if cmd == "poll" {
            return Ok(true);
        }
        if self.job.is_some()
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
                self.folder = text(&v, "key").to_owned();
                self.query.clear();
                self.page = 0;
            }
            "filter" => {
                let mut q = text(&v, "q").trim().to_owned();
                if v["unread"] == true {
                    q.push_str(" es:pendiente")
                }
                if v["file"] == true {
                    q.push_str(" con:adjunto")
                }
                self.query = q.to_lowercase();
                self.page = 0;
            }
            "prev" => self.page = (self.page - 1).max(0),
            "next" => self.page += 1,
            "settings" => {
                self.settings()?;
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
            "compose" | "edit" | "reply" | "forward" => {
                self.compose(cmd)?;
                return Ok(true);
            }
            "sync" | "older" => {
                if self.demo {
                    return Err("La demostración funciona sin conexión".into());
                }
                if self.password.is_empty() {
                    self.settings()?;
                }
                if self.password.is_empty() {
                    return Ok(true);
                }
                let a = self.account()?;
                let path = self.path.clone();
                let older = cmd == "older";
                status("Recibiendo correo por IMAP…");
                self.job = Some(thread::spawn(move || {
                    Ok(a.sync(&Store::open(&path)?, older)?.to_string())
                }));
                return Ok(true);
            }
            "import" => {
                let v = ui("import", json!({}));
                let file = PathBuf::from(text(&v, "path"));
                if file.as_os_str().is_empty() {
                    return Ok(true);
                }
                if self.demo {
                    status(&self.db.import_file(&file)?.to_string());
                } else {
                    let path = self.path.clone();
                    status("Importando mensajes…");
                    self.job = Some(thread::spawn(move || {
                        Ok(Store::open(&path)?.import_file(&file)?.to_string())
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

pub fn run(db: Store, path: PathBuf, demo: bool, screenshot: Option<String>) -> Result<()> {
    ui(
        "init",
        json!({"style":include_str!("../ui/style.qss"),"logo":include_str!("../ui/rustbird.svg"),"folders":FOLDERS}),
    );
    let mut app = App {
        db,
        path,
        demo,
        password: String::new(),
        folder: "inbox".into(),
        query: String::new(),
        page: 0,
        selected: None,
        job: None,
    };
    app.refresh(None)?;
    if let Some(path) = screenshot {
        if ui("snapshot", json!({"path":path}))["ok"] != true {
            return Err("No se pudo guardar la captura".into());
        }
    } else {
        loop {
            if app.job.as_ref().is_some_and(JoinHandle::is_finished) {
                let job = app.job.take().unwrap();
                match job.join().map_err(|_| "La tarea se interrumpió")? {
                    Ok(report) => status(&report),
                    Err(e) => {
                        status("Operación interrumpida");
                        error(&e.to_string());
                    }
                }
                app.refresh(None)?;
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

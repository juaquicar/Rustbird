//! Manual DAV sync with a preview. Separate bindings for each local mailbox,
//! service, collection and user. A partial listing can never delete local data.
pub mod google;
use crate::{
    Result, agenda,
    contacts::carddav,
    sqlite::Value::Text,
    store::Store,
    vault::{self, Action},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Contacts,
    Calendar,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Contacts => "contacts",
            Self::Calendar => "calendar",
        }
    }
    fn extension(self) -> &'static str {
        if self == Self::Contacts { "vcf" } else { "ics" }
    }
    fn entries(self, store: &Store) -> Result<BTreeMap<String, String>> {
        let rows = match self {
            Self::Contacts => carddav::dav_entries(store)?,
            Self::Calendar => agenda::dav_entries(store)?,
        };
        Ok(rows.into_iter().collect())
    }
    fn item(self, store: &Store, uid: &str) -> Result<Option<String>> {
        match self {
            Self::Contacts => carddav::dav_item(store, uid),
            Self::Calendar => agenda::dav_item(store, uid),
        }
    }
    fn uid(self, body: &str) -> Result<String> {
        match self {
            Self::Contacts => carddav::dav_uid(body),
            Self::Calendar => agenda::dav_uid(body),
        }
    }
    fn apply(self, store: &Store, body: &str, old: Option<&str>) -> Result<String> {
        match self {
            Self::Contacts => carddav::dav_put(store, body, old),
            Self::Calendar => agenda::dav_put(store, body, old),
        }
    }
    fn remove(self, store: &Store, uid: &str) -> Result<()> {
        match self {
            Self::Contacts => carddav::dav_remove(store, uid),
            Self::Calendar => agenda::dav_remove(store, uid),
        }
    }
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn hash(data: &str) -> String {
    blake3::hash(data.as_bytes()).to_hex().to_string()
}
type Ui = fn(&str, Value) -> Value;
struct Client<'a> {
    kind: Kind,
    scope: String,
    settings: Value,
    ui: &'a mut dyn FnMut(&str, Value) -> Value,
}
impl Client<'_> {
    fn request(&mut self, method: &str, href: &str, tag: &str, body: &str) -> Result<Value> {
        let v = (self.ui)(
            "dav-request",
            json!({
                "kind":self.kind.name(),"url":self.settings["url"],"user":self.settings["user"],"password":self.settings["password"],
                "method":method,"href":href,"etag":tag,"body":body
            }),
        );
        if v["cancelled"] == true {
            return Err(
                "Sincronización cancelada. Se conservan las operaciones ya confirmadas.".into(),
            );
        }
        if let Some(reason) = v["error"].as_str() {
            if method == "get" && matches!(v["status"].as_i64(), Some(404 | 410)) {
                return Ok(json!({"missing":true}));
            }
            return Err(reason.to_owned().into());
        }
        Ok(v)
    }
}

struct Link {
    uid: String,
    tag: String,
    digest: String,
}
fn links(store: &Store, scope: &str) -> Result<BTreeMap<String, Link>> {
    let db = store.connection();
    db.exec(
        "CREATE TABLE IF NOT EXISTS dav_links(
        kind TEXT NOT NULL, scope TEXT NOT NULL, href TEXT NOT NULL, uid TEXT NOT NULL,
        etag TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(scope,href),UNIQUE(kind,uid))",
        &[],
    )?;
    Ok(db
        .query(
            "SELECT href,uid,etag,digest FROM dav_links WHERE scope=?",
            &[Text(scope)],
            |r| {
                (
                    r.text(0),
                    Link {
                        uid: r.text(1),
                        tag: r.text(2),
                        digest: r.text(3),
                    },
                )
            },
        )?
        .into_iter()
        .collect())
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    NewRemote,
    NewLocal,
    RemoteChanged,
    LocalChanged,
    Conflict,
    RemoteGone,
    LocalGone,
}
struct Edit {
    change: Change,
    uid: String,
    href: String,
    tag: String,
    local: Option<String>,
    remote: Option<String>,
    previous: Option<Link>,
}
impl Edit {
    fn options(&self) -> (&'static str, &'static [&'static str]) {
        match self.change {
            Change::NewRemote => ("Nuevo en el servidor", &["pull", "skip"]),
            Change::NewLocal => ("Solo en este equipo", &["skip", "push"]),
            Change::LocalChanged => ("Modificado en este equipo", &["skip", "push", "pull"]),
            Change::RemoteChanged => ("Modificado en el servidor", &["skip", "pull", "push"]),
            Change::Conflict => ("Versiones distintas", &["skip", "pull", "push"]),
            Change::RemoteGone => ("Ausente en el servidor", &["skip", "push", "remove-local"]),
            Change::LocalGone => (
                "Eliminado en este equipo",
                &["skip", "pull", "remove-remote"],
            ),
        }
    }
    fn actions(&self, c: &Client<'_>) -> Vec<&'static str> {
        self.options()
            .1
            .iter()
            .copied()
            .filter(|action| match *action {
                "remove-remote" => {
                    c.settings["readonly"] != true
                        && !(c.settings["google"] == true && c.kind == Kind::Contacts)
                }
                "push" => {
                    c.settings["readonly"] != true
                        && !(c.settings["google"] == true && self.change == Change::RemoteGone)
                }
                _ => true,
            })
            .collect()
    }
    fn row(&self, c: &Client<'_>) -> Value {
        let reason = self.options().0;
        let options = self.actions(c);
        let (local, local_details) = preview(self.local.as_deref());
        let (remote, mut remote_details) = preview(self.remote.as_deref());
        if self.remote.is_none() && !self.tag.is_empty() {
            remote_details = "Sin cambios desde la última sincronización".into();
        }
        let label = if !local.is_empty() {
            local.clone()
        } else if !remote.is_empty() {
            remote.clone()
        } else {
            self.uid.clone()
        };
        json!({"title":label,"reason":reason,"options":options,"local":local_details,"remote":remote_details})
    }
}
// Show the editable fields as plain text. Never include a large binary
// property such as PHOTO in the review table.
fn preview(body: Option<&str>) -> (String, String) {
    let Some(body) = body else {
        return (String::new(), "Ausente".into());
    };
    let mut name = String::new();
    let mut details = Vec::new();
    let mut continued = false;
    for line in body.lines() {
        if line.starts_with([' ', '\t']) {
            if continued && let Some(s) = details.last_mut() {
                String::push_str(s, &line[1..]);
            }
            continue;
        }
        continued = false;
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        let key = head
            .split(';')
            .next()
            .unwrap_or("")
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        let label = match key.as_str() {
            "FN" | "SUMMARY" => {
                if name.is_empty() {
                    name = value.chars().take(180).collect();
                }
                if key == "FN" { "Nombre" } else { "Título" }
            }
            "EMAIL" => "Correo",
            "TEL" => "Teléfono",
            "ORG" => "Empresa",
            "NOTE" | "DESCRIPTION" => "Notas",
            "DTSTART" => "Inicio",
            "DTEND" => "Fin",
            "DUE" => "Vencimiento",
            "LOCATION" => "Lugar",
            "STATUS" => "Estado",
            "RRULE" => "Repetición",
            "TRIGGER" => "Aviso",
            "PRIORITY" => "Prioridad",
            _ => continue,
        };
        details.push(format!("{label} · {value}"));
        continued = true;
    }
    let mut summary = details.join("\n");
    if summary.len() > 4096 {
        summary.truncate(summary.floor_char_boundary(4096));
        summary.push('…');
    }
    (name, summary)
}

#[derive(Default)]
struct Plan {
    edits: Vec<Edit>,
    skipped: usize,
    unchanged: usize,
}

fn prepare(store: &Store, c: &mut Client<'_>) -> Result<Plan> {
    let listing = c.request("list", "", "", "")?;
    let entries = listing["entries"]
        .as_array()
        .ok_or("Listado DAV incompleto")?;
    let mut previous = links(store, &c.scope)?;
    // A user switching providers must never bulk-publish the previous
    // collection. Also quarantine a matching remote UID in the new collection.
    let other: HashSet<_> = store
        .connection()
        .query(
            "SELECT uid FROM dav_links WHERE kind=? AND scope<>?",
            &[Text(c.kind.name()), Text(&c.scope)],
            |r| r.text(0),
        )?
        .into_iter()
        .collect();
    let mut local = c.kind.entries(store)?;
    local.retain(|uid, _| !other.contains(uid));
    let mut addresses = HashSet::new();
    let mut duplicate_addresses = HashSet::new();
    if c.kind == Kind::Contacts {
        for email in crate::contacts::suggestions(store)? {
            addresses.insert(email.to_ascii_lowercase());
        }
    }
    let mut plan = Plan::default();
    let mut seen = HashSet::new();
    let mut uids = HashSet::new();
    let known: HashMap<_, _> = previous
        .iter()
        .map(|(href, link)| (link.uid.clone(), href.clone()))
        .collect();
    let mut budget = 64usize * 1024 * 1024;
    for entry in entries {
        let href = field(entry, "href").to_owned();
        let tag = field(entry, "etag").to_owned();
        if href.is_empty() || tag.is_empty() || !seen.insert(href.clone()) {
            return Err("Listado DAV ambiguo".into());
        }
        let old = previous.remove(&href);
        if entry["excluded"] == true {
            if let Some(link) = old {
                local.remove(&link.uid);
            }
            plan.skipped += 1;
            continue;
        }
        let remote_changed = old.as_ref().is_none_or(|b| b.tag != tag);
        let (uid, remote) = if !remote_changed {
            (old.as_ref().unwrap().uid.clone(), None)
        } else {
            let reply = c.request("get", &href, &tag, "")?;
            if reply["missing"] == true || field(&reply, "etag") != tag {
                return Err("La colección ha cambiado. Vuelve a sincronizar.".into());
            }
            let body = field(&reply, "body");
            budget = budget
                .checked_sub(body.len())
                .ok_or("Los cambios DAV superan 64 MiB")?;
            let Ok(uid) = c.kind.uid(body) else {
                // Never offer to publish a formerly linked resource as new
                // just because we cannot parse its latest server version.
                if let Some(link) = old {
                    local.remove(&link.uid);
                }
                plan.skipped += 1;
                continue;
            };
            if old.as_ref().is_some_and(|l| l.uid != uid)
                || known.get(&uid).is_some_and(|h| h != &href)
            {
                return Err("Ha cambiado la identidad o la ruta de un recurso DAV. Revisa la colección antes de continuar.".into());
            }
            (uid, Some(body.to_owned()))
        };
        if !uids.insert(uid.clone()) {
            return Err("El servidor contiene UID duplicados".into());
        }
        if other.contains(&uid) {
            plan.skipped += 1;
            continue;
        }
        // A pre-existing address with a different UID must not be
        // merged by email alone, or abort the rest of the selected downloads.
        if c.kind == Kind::Contacts
            && old.is_none()
            && !local.contains_key(&uid)
            && let Some(data) = remote.as_deref()
        {
            let emails = carddav::dav_emails(data)?
                .into_iter()
                .map(|email| email.to_ascii_lowercase())
                .collect::<Vec<_>>();
            if emails.iter().any(|e| addresses.contains(e)) {
                duplicate_addresses.extend(emails);
                plan.skipped += 1;
                continue;
            }
            addresses.extend(emails);
        }
        let body = local.remove(&uid);
        let change = match (&old, &body) {
            (None, None) => Change::NewRemote,
            (None, Some(_)) => Change::Conflict,
            (Some(_), None) => Change::LocalGone,
            (Some(link), Some(data)) => match (hash(data) != link.digest, remote_changed) {
                (false, false) => {
                    plan.unchanged += 1;
                    continue;
                }
                (true, true) => Change::Conflict,
                (false, true) => Change::RemoteChanged,
                (true, false) => Change::LocalChanged,
            },
        };
        plan.edits.push(Edit {
            uid,
            href,
            tag,
            local: body,
            remote,
            change,
            previous: old,
        });
    }
    for (href, link) in previous {
        let uid = link.uid.clone();
        let body = local.remove(&uid);
        if body.is_none() {
            continue;
        }
        plan.edits.push(Edit {
            uid,
            href,
            tag: String::new(),
            local: body,
            remote: None,
            change: Change::RemoteGone,
            previous: Some(link),
        });
    }
    for (uid, body) in local {
        if c.kind == Kind::Contacts
            && !duplicate_addresses.is_empty()
            && carddav::dav_emails(&body)?
                .iter()
                .any(|e| duplicate_addresses.contains(&e.to_ascii_lowercase()))
        {
            continue;
        }
        if c.settings["readonly"] == true
            || (c.settings["google"] == true
                && c.kind == Kind::Calendar
                && body.contains("\r\nBEGIN:VTODO\r\n"))
        {
            continue;
        }
        let href = format!("{}.{}", hash(&uid), c.kind.extension());
        plan.edits.push(Edit {
            uid,
            href,
            tag: String::new(),
            local: Some(body),
            remote: None,
            change: Change::NewLocal,
            previous: None,
        });
    }
    Ok(plan)
}

impl Edit {
    // Reject a stale preview even if a second instance edited the same row.
    fn validate(&self, store: &Store, c: &Client<'_>) -> Result<()> {
        let actual = c.kind.item(store, &self.uid)?;
        let saved = store
            .connection()
            .query(
                "SELECT scope,href,etag,digest FROM dav_links WHERE kind=? AND uid=?",
                &[Text(c.kind.name()), Text(&self.uid)],
                |r| (r.text(0), r.text(1), r.text(2), r.text(3)),
            )?
            .pop();
        let expected = self.previous.as_ref().map(|p| {
            (
                c.scope.clone(),
                self.href.clone(),
                p.tag.clone(),
                p.digest.clone(),
            )
        });
        if actual != self.local || saved != expected {
            return Err(
                "El elemento cambió después de la vista previa. Vuelve a sincronizar.".into(),
            );
        }
        Ok(())
    }
    fn commit(
        &self,
        store: &Store,
        c: &Client<'_>,
        href: &str,
        tag: &str,
        body: Option<&str>,
    ) -> Result<()> {
        if tag.is_empty() || href.is_empty() {
            return Err("El servidor no confirmó el recurso".into());
        }
        let db = store.connection();
        db.write(|| {
            self.validate(store, c)?;
            if let Some(raw) = body {
                let uid =
                    c.kind
                        .apply(store, raw, self.local.as_ref().map(|_| self.uid.as_str()))?;
                if uid != self.uid {
                    return Err("El servidor cambió el identificador".into());
                }
            }
            let digest = hash(
                &c.kind
                    .item(store, &self.uid)?
                    .ok_or("No se pudo leer el elemento local")?,
            );
            db.exec(
                "INSERT INTO dav_links(kind,scope,href,uid,etag,digest) VALUES(?,?,?,?,?,?)
                 ON CONFLICT(kind,uid) DO UPDATE SET href=excluded.href,
                 etag=excluded.etag,digest=excluded.digest",
                &[
                    Text(c.kind.name()),
                    Text(&c.scope),
                    Text(href),
                    Text(&self.uid),
                    Text(tag),
                    Text(&digest),
                ],
            )?;
            Ok(())
        })
    }
    fn fetched(&self, c: &mut Client<'_>) -> Result<String> {
        let v = c.request("get", &self.href, &self.tag, "")?;
        if field(&v, "etag") != self.tag || c.kind.uid(field(&v, "body"))? != self.uid {
            return Err("El recurso ha cambiado".into());
        }
        Ok(field(&v, "body").to_owned())
    }
    fn execute(&self, store: &Store, c: &mut Client<'_>, action: &str) -> Result<()> {
        if !self.actions(c).contains(&action) {
            return Err("Operación de sincronización no permitida".into());
        }
        self.validate(store, c)?;
        match action {
            "pull" => {
                let body = match &self.remote {
                    Some(data) => data.clone(),
                    None => self.fetched(c)?,
                };
                self.commit(store, c, &self.href, &self.tag, Some(&body))
            }
            "push" => {
                let local = self.local.as_ref().ok_or("Falta el objeto local")?;
                let body = if c.kind == Kind::Contacts
                    && !self.tag.is_empty()
                    && c.settings["google"] != true
                {
                    let original = match &self.remote {
                        Some(data) => data.clone(),
                        None => self.fetched(c)?,
                    };
                    carddav::overlay(&original, local)?
                } else {
                    local.clone()
                };
                let response = c.request("put", &self.href, &self.tag, &body)?;
                let href = field(&response, "href");
                let mut tag = field(&response, "etag").to_owned();
                if tag.is_empty() {
                    let confirmation = c.request("get", href, "", "")?;
                    if field(&confirmation, "body").replace("\r\n", "\n")
                        != body.replace("\r\n", "\n")
                    {
                        return Err("El servidor ha transformado el recurso. Comprueba los cambios antes de repetir la operación.".into());
                    }
                    tag = field(&confirmation, "etag").into();
                }
                self.commit(store, c, href, &tag, None)
            }
            "remove-local" | "remove-remote" => {
                if action == "remove-remote" {
                    c.request("delete", &self.href, &self.tag, "")?;
                } else if c.request("get", &self.href, "", "")?["missing"] != true {
                    return Err("No se pudo confirmar la baja remota".into());
                }
                let db = store.connection();
                db.write(|| {
                    self.validate(store, c)?;
                    if action == "remove-local" {
                        c.kind.remove(store, &self.uid)?;
                    }
                    db.exec(
                        "DELETE FROM dav_links WHERE scope=? AND uid=?",
                        &[Text(&c.scope), Text(&self.uid)],
                    )?;
                    Ok(())
                })
            }
            _ => Ok(()),
        }
    }
}

fn secret(ui: Ui, key: &str, action: Action) -> Result<Option<String>> {
    vault::run(key.into(), action, |show| {
        ui("keyring", json!({"show":show}))["cancelled"] != true
    })
}
fn scope_of(kind: Kind, url: &str, user: &str) -> String {
    hash(&json!([kind.name(), url, user]).to_string())
}
fn vault_key(scope: &str, slot: &str) -> String {
    hash(&json!(["dav", scope, slot]).to_string())
}

pub fn run(store: &Store, calendar: bool, mut ui: Ui) -> Result<()> {
    let kind = if calendar {
        Kind::Calendar
    } else {
        Kind::Contacts
    };
    let prefix = format!("dav_{}", kind.name());
    let keys = ["url", "user", "slot"].map(|k| format!("{prefix}_{k}"));
    let url = store.setting(&keys[0])?;
    let user = store.setting(&keys[1])?;
    let slot = store.setting(&keys[2])?;
    let old_scope = scope_of(kind, &url, &user);
    let mut settings = ui(
        "dav-settings",
        json!({"kind":kind.name(),"url":url,"user":user,"remember":!slot.is_empty()}),
    );
    if settings["forget"] == true {
        if !slot.is_empty() {
            secret(ui, &vault_key(&old_scope, &slot), Action::Clear)?;
        }
        store.configure(&[(&keys[0], ""), (&keys[1], ""), (&keys[2], "")])?;
        return Ok(());
    }
    if settings["url"].is_null() {
        return Ok(());
    }
    let url = field(&settings, "url").to_owned();
    let user = field(&settings, "user").to_owned();
    let scope = scope_of(kind, &url, &user);
    let same = scope == old_scope && !slot.is_empty();
    if field(&settings, "password").is_empty() && same {
        settings["password"] = json!(
            secret(ui, &vault_key(&scope, &slot), Action::Read)?
                .ok_or("Introduce la contraseña de DAV de nuevo")?
        );
    }
    let raw_ui = ui;
    let mut client = Client {
        kind,
        scope,
        settings,
        ui: &mut ui,
    };
    let plan = prepare(store, &mut client)?;
    let remember = client.settings["remember"] == true;
    let new_slot = if remember {
        let new = if same {
            slot.clone()
        } else {
            store
                .connection()
                .query("SELECT lower(hex(randomblob(32)))", &[], |r| r.text(0))?
                .remove(0)
        };
        secret(
            raw_ui,
            &vault_key(&client.scope, &new),
            Action::Write(field(&client.settings, "password").to_owned()),
        )?;
        new
    } else {
        String::new()
    };
    store.configure(&[(&keys[0], &url), (&keys[1], &user), (&keys[2], &new_slot)])?;
    if !slot.is_empty() && (!same || !remember) {
        secret(raw_ui, &vault_key(&old_scope, &slot), Action::Clear)?;
    }
    review(store, &mut client, plan)
}
fn review(store: &Store, c: &mut Client<'_>, plan: Plan) -> Result<()> {
    let rows = plan.edits.iter().map(|e| e.row(c)).collect::<Vec<_>>();
    let mut done = 0usize;
    let mut errors = Vec::new();
    if !rows.is_empty() {
        let review = (c.ui)(
            "dav-review",
            json!({"rows":rows,"kind":c.kind.name(),"url":c.settings["url"],"title":c.settings["title"],"skipped":plan.skipped}),
        );
        let Some(actions) = review["actions"].as_array() else {
            return Ok(());
        };
        if actions.len() != rows.len() {
            return Err("Revisión DAV incompleta".into());
        }
        for ((edit, action), row) in plan.edits.iter().zip(actions).zip(&rows) {
            let op = action.as_str().unwrap_or("skip");
            if op == "skip" {
                continue;
            }
            // Stop on the first failure. Already committed operations are
            // independently versioned and will be detected on the next run.
            if let Err(e) = edit.execute(store, c, op) {
                errors.push(format!("{} · {e}", field(row, "title")));
                break;
            }
            done += 1;
        }
    }
    (c.ui)(
        "dav-result",
        json!({"done":done,"unchanged":plan.unchanged,"unsupported":plan.skipped,"pending":rows.len()-done,"errors":errors}),
    );
    Ok(())
}

#[cfg(test)]
mod tests;

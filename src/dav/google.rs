//! Google REST adapters. The same preview, local transaction, UID bindings and
//! conflict rules are used for DAV and Google. No tokens go into the profile.
use super::*;
mod event;
mod person;

const PEOPLE: &str = "https://people.googleapis.com/v1";
const CALENDAR: &str = "https://www.googleapis.com/calendar/v3";
const IDENTITY: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const FIELDS: &str = "personFields=metadata,names,emailAddresses,phoneNumbers,organizations,biographies&sources=READ_SOURCE_TYPE_CONTACT";
const INVALID: &str = "Respuesta de Google incompleta. No se ha podido confirmar la operación.";
const LIMIT: &str = "La colección supera el límite de 10.000 elementos o 64 MiB.";

fn required<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    let s = field(v, k);
    if s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control) {
        Err(INVALID.into())
    } else {
        Ok(s)
    }
}
fn encode(v: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for byte in v.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_~".contains(&byte) {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").unwrap();
        }
    }
    out
}

struct Api {
    ui: Ui,
    token: String,
}
impl Api {
    fn request(&self, method: &str, url: &str, body: Value, tag: &str) -> Result<Option<Value>> {
        let reply = (self.ui)(
            "google-request",
            json!({"url":url,"method":method,"body":body,"token":self.token,"etag":tag}),
        );
        if reply["cancelled"] == true {
            return Err("Operación cancelada. Revisa los cambios antes de continuar.".into());
        }
        let message = match reply["status"].as_i64() {
            Some(200 | 201 | 204) if reply["data"].is_object() => {
                return Ok(Some(reply["data"].clone()));
            }
            Some(404 | 410) if method == "GET" => return Ok(None),
            Some(401) => "La autorización de Google ha caducado. Vuelve a iniciar sesión.",
            Some(403) => {
                "Google ha denegado la solicitud. Comprueba los permisos, la API y su cuota."
            }
            Some(400 | 409 | 412) => {
                "Google rechazó los cambios. Revisa la versión del elemento y vuelve a sincronizar."
            }
            Some(429) => "Se ha alcanzado el límite de Google. Vuelve a intentarlo más tarde.",
            _ if method != "GET" => {
                "Google no confirmó la escritura. Comprueba el servidor antes de volver a enviarla."
            }
            _ => "No se pudo completar la consulta a Google.",
        };
        Err(message.into())
    }
    fn get(&self, url: &str) -> Result<Value> {
        self.request("GET", url, Value::Null, "")?
            .ok_or_else(|| INVALID.into())
    }
    fn list(&self, base: &str, key: &str) -> Result<Vec<Value>> {
        let mut next = String::new();
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        let mut budget = 64 * 1024 * 1024usize;
        loop {
            let url = format!("{base}{next}");
            let mut page = self.get(&url)?;
            budget = budget.checked_sub(page.to_string().len()).ok_or(LIMIT)?;
            // People connections can be absent on an empty address book.
            let empty = key == "connections"
                && rows.is_empty()
                && page["totalPeople"].as_i64().unwrap_or(0) == 0
                && page.get("nextPageToken").is_none();
            match page.get_mut(key) {
                Some(Value::Array(entries)) => rows.append(entries),
                None if empty => {}
                _ => return Err(INVALID.into()),
            }
            if rows.len() > 10000 {
                return Err(LIMIT.into());
            }
            if page.get("nextPageToken").is_none() {
                break;
            }
            let token = required(&page, "nextPageToken")?;
            if !seen.insert(token.to_owned()) || seen.len() > 250 {
                return Err(INVALID.into());
            }
            next = format!("&pageToken={}", encode(token));
        }
        Ok(rows)
    }
}

struct Login {
    api: Api,
    subject: String,
    email: String,
}
fn login(store: &Store, kind: Kind, ui: Ui) -> Result<Option<Login>> {
    let service = format!("google-{}", kind.name());
    let keys = ["client", "slot", "email"].map(|k| format!("{service}-{k}"));
    let mut id = store.setting(&keys[0])?;
    if id.is_empty() && store.setting("provider")? == "google" {
        id = store.setting("oauth_client")?;
    }
    let slot = store.setting(&keys[1])?;
    let old = vault_key(&service, &slot);
    let args = ui(
        "google-settings",
        json!({"kind":kind.name(),"client_id":id,"saved":!slot.is_empty(),"email":store.setting(&keys[2])?}),
    );
    if args["forget"] == true {
        if !slot.is_empty() {
            secret(ui, &old, Action::Clear)?;
        }
        store.configure(&[(&keys[0], ""), (&keys[1], ""), (&keys[2], "")])?;
        return Ok(None);
    }
    let client = field(&args, "client_id");
    if client.is_empty() {
        return Ok(None);
    }
    let reuse = args["reuse"] == true && id == client && !slot.is_empty();
    let saved: Value = if reuse {
        let data = secret(ui, &old, Action::Read)?
            .ok_or("Desmarca la autorización guardada y vuelve a iniciar sesión.")?;
        serde_json::from_str(&data)?
    } else {
        Value::Null
    };
    let client_secret = if reuse {
        field(&saved, "secret")
    } else {
        field(&args, "client_secret")
    };
    let grant = ui(
        "oauth",
        json!({"provider":service,"client_id":client,"client_secret":client_secret,
        "refresh":saved["refresh"],"email":store.setting("email")?}),
    );
    if let Some(e) = grant["error"].as_str() {
        return Err(e.to_string().into());
    }
    let Some(token) = grant["access"].as_str() else {
        return Ok(None);
    };
    let api = Api {
        ui,
        token: token.to_owned(),
    };
    let identity = api.get(IDENTITY)?;
    let subject = required(&identity, "sub")?.to_owned();
    let email = required(&identity, "email")?.to_owned();
    if identity["email_verified"] != true || (reuse && saved["subject"] != subject) {
        return Err("No se pudo verificar la identidad de la cuenta de Google.".into());
    }
    let mut next = String::new();
    if args["remember"] == true {
        let refresh = required(&grant, "refresh").map_err(
            |_| "Google no devolvió un permiso renovable. Vuelve a autorizar o desmarca Guardar.",
        )?;
        next = if reuse {
            slot.clone()
        } else {
            store
                .connection()
                .query("SELECT lower(hex(randomblob(32)))", &[], |r| r.text(0))?
                .remove(0)
        };
        let data = json!({"refresh":refresh,"secret":client_secret,"subject":subject});
        secret(
            ui,
            &vault_key(&service, &next),
            Action::Write(data.to_string()),
        )?;
    }
    store.configure(&[(&keys[0], client), (&keys[1], &next), (&keys[2], &email)])?;
    if !slot.is_empty() && next != slot {
        secret(ui, &old, Action::Clear)?;
    }
    Ok(Some(Login {
        api,
        subject,
        email,
    }))
}

struct Collection {
    kind: Kind,
    id: String,
    title: String,
    readonly: bool,
    rows: BTreeMap<String, Value>,
}
impl Collection {
    fn load(store: &Store, kind: Kind, account: &Login) -> Result<Option<Self>> {
        let api = &account.api;
        let (id, title, readonly, items) = match kind {
            Kind::Contacts => {
                let url = format!("{PEOPLE}/people/me/connections?pageSize=200&{FIELDS}");
                (
                    String::new(),
                    format!("Google Contacts · {}", account.email),
                    false,
                    api.list(&url, "connections")?,
                )
            }
            Kind::Calendar => {
                let mut options = Vec::new();
                for entry in api.list(
                    &format!(
                        "{CALENDAR}/users/me/calendarList?maxResults=250&minAccessRole=reader"
                    ),
                    "items",
                )? {
                    let id = required(&entry, "id")?;
                    let role = field(&entry, "accessRole");
                    if !matches!(role, "reader" | "writer" | "owner")
                        || entry["deleted"] == true
                        || matches!(id, "." | "..")
                    {
                        continue;
                    }
                    let name = entry["summaryOverride"]
                        .as_str()
                        .or(entry["summary"].as_str())
                        .unwrap_or(id);
                    options.push(json!({"id":id,"name":name,"primary":entry["primary"]==true,"readonly":role=="reader"}));
                }
                if options.is_empty() {
                    return Err("La cuenta no tiene calendarios accesibles.".into());
                }
                options.sort_by_key(|v| v["primary"] != true);
                let key = format!("google-last-{}", hash(&account.subject));
                let choice = (api.ui)(
                    "google-calendars",
                    json!({"email":account.email,"calendars":options,"last":store.setting(&key)?}),
                );
                let Some(selected) = choice["id"].as_str() else {
                    return Ok(None);
                };
                let item = options
                    .iter()
                    .find(|c| c["id"] == selected)
                    .ok_or(INVALID)?;
                store.configure(&[(&key, selected)])?;
                let url = format!(
                    "{CALENDAR}/calendars/{}/events?maxResults=250&singleEvents=false&showDeleted=true",
                    encode(selected)
                );
                let title = format!("{} · {}", account.email, field(item, "name"));
                (
                    selected.to_owned(),
                    title,
                    item["readonly"] == true,
                    api.list(&url, "items")?,
                )
            }
        };
        let mut rows = BTreeMap::new();
        let mut exceptions = HashSet::new();
        for row in items {
            if kind == Kind::Calendar {
                if let Some(master) = row["recurringEventId"].as_str() {
                    exceptions.insert(master.to_owned());
                    continue;
                }
                if row["status"] == "cancelled" {
                    continue;
                }
            }
            let name = key(kind, &row)?.to_owned();
            required(&row, "etag")?;
            if rows.insert(name, row).is_some() {
                return Err(INVALID.into());
            }
        }
        for master in exceptions {
            if let Some(row) = rows.get_mut(&master) {
                row["excluded"] = json!(true);
            }
        }
        Ok(Some(Self {
            kind,
            id,
            title,
            readonly,
            rows,
        }))
    }
    fn url(&self, name: &str) -> String {
        match self.kind {
            Kind::Contacts => format!("{PEOPLE}/people/{}?{FIELDS}", encode(name)),
            Kind::Calendar => format!(
                "{CALENDAR}/calendars/{}/events/{}",
                encode(&self.id),
                encode(name)
            ),
        }
    }
}
fn key(kind: Kind, v: &Value) -> Result<&str> {
    let name = match kind {
        Kind::Contacts => required(v, "resourceName")?
            .strip_prefix("people/")
            .ok_or(INVALID)?,
        Kind::Calendar => required(v, "id")?,
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(INVALID.into());
    }
    Ok(name)
}

struct Bridge<'a> {
    api: &'a Api,
    collection: Collection,
    known: BTreeMap<String, Link>,
    scope: String,
}

impl Bridge<'_> {
    fn serve(&self, query: Value) -> Result<Value> {
        let c = &self.collection;
        let name = field(&query, "href");
        let tag = field(&query, "etag");
        let method = field(&query, "method");
        if method == "list" {
            let entries = c
                .rows
                .iter()
                .map(|(href, item)| json!({"href":href,"etag":item["etag"],"excluded":item["excluded"]==true}))
                .collect::<Vec<_>>();
            return Ok(json!({"entries":entries}));
        }
        let row = c.rows.get(name);
        if method == "get" && tag.is_empty() && self.known.contains_key(name) {
            let found = self.api.request("GET", &c.url(name), Value::Null, "")?;
            if found.is_none()
                || (c.kind == Kind::Calendar
                    && found.as_ref().is_some_and(|v| v["status"] == "cancelled"))
            {
                return Ok(json!({"status":404,"error":"Ausente"}));
            }
            return Err("El recurso sigue en el servidor.".into());
        }
        if !tag.is_empty() && row.is_none_or(|v| v["etag"] != tag) {
            return Err(INVALID.into());
        }
        if method == "get" {
            let item = row.ok_or(INVALID)?;
            let uid = self
                .known
                .get(name)
                .map(|link| link.uid.clone())
                .unwrap_or_else(|| {
                    format!(
                        "{}@google.rustbird",
                        hash(&format!("{}/{}", self.scope, name))
                    )
                });
            let body = match c.kind {
                Kind::Contacts => person::card(item, &uid),
                Kind::Calendar => event::ics(item, &uid),
            };
            // Empty bodies fail strict parsing and are counted as unsupported.
            return Ok(json!({"body":body.unwrap_or_default(),"etag":tag,"href":name}));
        }
        if c.readonly || (!tag.is_empty() && row.is_none()) {
            return Err("Calendario de solo lectura.".into());
        }
        if method == "delete" && c.kind == Kind::Calendar && !tag.is_empty() {
            self.api.request("DELETE", &c.url(name), Value::Null, tag)?;
            return Ok(json!({}));
        }
        if method != "put" || row.is_some() == tag.is_empty() {
            return Err(INVALID.into());
        }
        let local = field(&query, "body");
        let result = match c.kind {
            Kind::Contacts => person::write(self.api, row, name, local)?,
            Kind::Calendar => event::write(self.api, c, row, name, local, tag)?,
        };
        let new_name = key(c.kind, &result)?;
        if (row.is_some() && name != new_name) || (row.is_none() && c.rows.contains_key(new_name)) {
            return Err(INVALID.into());
        }
        Ok(json!({"href":new_name,"etag":required(&result,"etag")?}))
    }
}

pub fn run(store: &Store, calendar: bool, ui: Ui) -> Result<()> {
    let kind = if calendar {
        Kind::Calendar
    } else {
        Kind::Contacts
    };
    let Some(account) = login(store, kind, ui)? else {
        return Ok(());
    };
    let Some(collection) = Collection::load(store, kind, &account)? else {
        return Ok(());
    };
    let scope = hash(&json!(["google", kind.name(), account.subject, collection.id]).to_string());
    let settings = json!({"google":true,"readonly":collection.readonly,"title":collection.title});
    let bridge = Bridge {
        api: &account.api,
        collection,
        known: links(store, &scope)?,
        scope: scope.clone(),
    };
    let mut interact = |cmd: &str, v: Value| {
        if cmd == "dav-request" {
            bridge
                .serve(v)
                .unwrap_or_else(|e| json!({"error":e.to_string()}))
        } else {
            ui(cmd, v)
        }
    };
    let mut client = Client {
        kind,
        scope,
        settings,
        ui: &mut interact,
    };
    let plan = prepare(store, &mut client)?;
    review(store, &mut client, plan)
}

// Parse only the subset we serialize locally. Unknown properties are kept at
// Google by field masks or PATCH, never deleted by replacing the whole object.
fn properties(body: &str, start: &str) -> Vec<(String, String)> {
    let normalized = body.replace("\r\n ", "").replace("\r\n\t", "");
    let mut out = Vec::new();
    for line in normalized.lines().skip_while(|line| *line != start).skip(1) {
        let Some((head, raw)) = line.split_once(':') else {
            continue;
        };
        let mut s = String::new();
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n' | 'N') => s.push('\n'),
                    Some(other) => s.push(other),
                    None => break,
                }
            } else {
                s.push(c)
            }
        }
        out.push((head.to_owned(), s));
    }
    out
}
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace("\r\n", "\n")
        .replace(['\r', '\n'], "\\n")
}

#[cfg(test)]
mod tests;

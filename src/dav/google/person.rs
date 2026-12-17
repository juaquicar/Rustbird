use super::*;

fn first<'a>(person: &'a Value, k: &str) -> &'a Value {
    person[k]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|v| v["metadata"]["primary"] == true)
                .or(a.first())
        })
        .unwrap_or(&Value::Null)
}
fn source(person: &Value) -> Result<&Value> {
    let sources = person["metadata"]["sources"].as_array().ok_or(INVALID)?;
    let mut contacts = sources.iter().filter(|v| v["type"] == "CONTACT");
    let contact = contacts.next().ok_or(INVALID)?;
    required(contact, "etag")?;
    if contacts.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(contact)
}
fn name(person: &Value) -> &str {
    let names = first(person, "names");
    names["displayName"]
        .as_str()
        .or(names["unstructuredName"].as_str())
        .unwrap_or("")
}
pub(super) fn card(person: &Value, uid: &str) -> Result<String> {
    source(person)?;
    let mut body = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{}\r\n", escape(uid));
    for (property, value) in [
        ("FN", name(person)),
        ("ORG", field(first(person, "organizations"), "name")),
        ("TEL", field(first(person, "phoneNumbers"), "value")),
        ("NOTE", field(first(person, "biographies"), "value")),
    ] {
        if !value.is_empty() {
            body += &format!("{property}:{}\r\n", escape(value));
        }
    }
    let mut emails = person["emailAddresses"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    emails.sort_by_key(|v| v["metadata"]["primary"] != true);
    for email in emails {
        body += &format!("EMAIL:{}\r\n", escape(required(email, "value")?));
    }
    body += "END:VCARD\r\n";
    Ok(body)
}
fn labeled(value: &Value, s: &str) -> Value {
    let mut field = json!({"value":s});
    if let Some(t) = value["type"].as_str() {
        field["type"] = json!(t);
    }
    field
}
fn update(person: &Value, local: &str) -> Result<(Value, String)> {
    let mut patch = json!({});
    let mut email = Vec::new();
    let mut local_fields = HashMap::new();
    for (k, v) in properties(local, "BEGIN:VCARD") {
        let property = k.split(';').next().unwrap_or("").to_ascii_uppercase();
        if property == "EMAIL" {
            email.push(v);
        } else {
            local_fields.insert(property, v);
        }
    }
    if email.is_empty() && !local_fields.contains_key("TEL") {
        return Err(INVALID.into());
    }
    let mut old = person["emailAddresses"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    old.sort_by_key(|v| v["metadata"]["primary"] != true);
    if !old
        .iter()
        .map(|v| field(v, "value"))
        .eq(email.iter().map(String::as_str))
    {
        patch["emailAddresses"] = Value::Array(
            email
                .iter()
                .map(|s| {
                    let matched = old
                        .iter()
                        .find(|v| field(v, "value").eq_ignore_ascii_case(s))
                        .unwrap_or(&Value::Null);
                    labeled(matched, s)
                })
                .collect(),
        );
    }
    let value = |k: &str| local_fields.get(k).map(String::as_str).unwrap_or("");
    let n = value("FN");
    if n != name(person)
        && !(name(person).is_empty()
            && (email.first().is_some_and(|s| s == n) || n == value("TEL")))
    {
        patch["names"] = if n.is_empty() {
            json!([])
        } else {
            json!([{"unstructuredName":n}])
        };
    }
    for (k, prop, sub) in [
        ("TEL", "phoneNumbers", "value"),
        ("ORG", "organizations", "name"),
        ("NOTE", "biographies", "value"),
    ] {
        let original = first(person, prop);
        let s = value(k);
        if field(original, sub) == s {
            continue;
        }
        let mut all = person[prop].as_array().cloned().unwrap_or_default();
        let i = all.iter().position(|v| v == original).unwrap_or_default();
        let mut item = if !all.is_empty() {
            all.remove(i)
        } else {
            json!({})
        };
        if !s.is_empty() {
            if !item.is_object() {
                return Err(INVALID.into());
            }
            if let Some(fields) = item.as_object_mut() {
                for name in ["metadata", "formattedType", "canonicalForm"] {
                    fields.remove(name);
                }
            }
            item[sub] = json!(s);
            if prop == "biographies" {
                item["contentType"] = json!("TEXT_PLAIN");
            }
            all.insert(i, item);
        }
        patch[prop] = Value::Array(all);
    }
    let mask = patch
        .as_object()
        .ok_or(INVALID)?
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    if !person.is_null() {
        patch["metadata"] = json!({"sources":[source(person)?]});
        patch["resourceName"] = person["resourceName"].clone();
        patch["etag"] = person["etag"].clone();
    }
    Ok((patch, mask))
}
pub(super) fn write(api: &Api, row: Option<&Value>, name: &str, body: &str) -> Result<Value> {
    let (data, mask) = update(row.unwrap_or(&Value::Null), body)?;
    let (method, url) = if let Some(row) = row {
        if mask.is_empty() {
            return Ok(row.clone());
        }
        (
            "PATCH",
            format!(
                "{PEOPLE}/people/{}:updateContact?updatePersonFields={mask}&{FIELDS}",
                encode(name)
            ),
        )
    } else {
        ("POST", format!("{PEOPLE}/people:createContact?{FIELDS}"))
    };
    api.request(method, &url, data, "")?
        .ok_or_else(|| INVALID.into())
}

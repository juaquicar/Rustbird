//! Incoming mail is decoded by the MIME library of Evolution. No HTML renderer.
mod camel;
use crate::{MAX_MESSAGE, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};

#[derive(Default, Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
}
#[derive(Default, Debug)]
pub struct Mail {
    pub sender: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    pub message_id: String,
    pub reply_to: String,
    pub parent: String,
    pub date: i64,
    pub expunged: bool,
    pub read: bool,
    pub starred: bool,
    pub files: Vec<Attachment>,
}

pub fn parse(input: &[u8]) -> Result<Mail> {
    if input.len() > MAX_MESSAGE {
        return Err("Mensaje superior a 32 MiB".into());
    }
    if input.is_empty()
        || !input
            .split(|&v| v == b'\n')
            .take_while(|line| !line.trim_ascii().is_empty())
            .any(|line| line.contains(&b':'))
    {
        return Err("Cabeceras de correo no reconocidas".into());
    }
    camel::parse(input)
}

pub fn address(input: &str) -> &str {
    input
        .rsplit_once('<')
        .and_then(|(_, v)| v.split_once('>'))
        .map(|(v, _)| v)
        .unwrap_or(input)
        .trim()
}

pub fn valid_address(s: &str) -> bool {
    s.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && local.len() <= 64
            && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..")
            && local
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_\x60{|}~".contains(&c))
            && !domain.is_empty()
            && domain.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && s.len() <= 254
    })
}

pub fn recipients(s: &str) -> Result<Vec<&str>> {
    let list: Vec<_> = s.split([',', ';']).map(str::trim).collect();
    if list.iter().any(|addr| !valid_address(addr)) || list.len() > 100 {
        return Err("Usa direcciones como nombre@dominio.es separadas por comas".into());
    }
    Ok(list)
}

fn encoded(s: &str) -> String {
    let mut result = String::new();
    let mut rest = s;
    while !rest.is_empty() {
        let n = rest.floor_char_boundary(42.min(rest.len()));
        if !result.is_empty() {
            result.push_str("\r\n ");
        }
        result.push_str(&format!("=?UTF-8?B?{}?=", STANDARD.encode(&rest[..n])));
        rest = &rest[n..];
    }
    result
}
fn block(out: &mut String, data: &[u8]) {
    for chunk in data.chunks(57) {
        STANDARD.encode_string(chunk, out);
        out.push_str("\r\n")
    }
}

// Builds the exact bytes used for local drafts, SMTP DATA and sent mail.
pub fn compose(m: &Mail) -> Result<Vec<u8>> {
    if [&m.sender, &m.to, &m.subject, &m.parent]
        .iter()
        .any(|v| v.chars().any(char::is_control) || v.len() > 4096)
    {
        return Err("Cabecera no válida".into());
    }
    if m.body
        .len()
        .saturating_add(m.files.iter().map(|f| f.data.len()).sum::<usize>())
        > MAX_MESSAGE * 3 / 4
    {
        return Err("El correo supera el límite local".into());
    }
    let now = OffsetDateTime::now_utc();
    let token = format!(
        "{}-{}-{}",
        now.unix_timestamp_nanos(),
        std::process::id(),
        &blake3::hash(m.body.as_bytes()).to_hex()[..12]
    );
    let to =
        m.to.split([',', ';'])
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(",\r\n ");
    let mut out = format!(
        "Date: {}\r\nMessage-ID: <{token}@rustbird.local>\r\nFrom: {}\r\nTo: {to}\r\nSubject: {}\r\nMIME-Version: 1.0\r\n",
        now.format(&Rfc2822)?,
        m.sender,
        encoded(&m.subject)
    );
    if !m.parent.is_empty() && !m.parent.contains(['<', '>', ' ']) {
        out.push_str(&format!(
            "In-Reply-To: <{}>\r\nReferences: <{}>\r\n",
            m.parent, m.parent
        ));
    }
    if !m.files.is_empty() {
        out.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{token}\"\r\n\r\n--{token}\r\n"
        ));
    }
    out.push_str(
        "Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n",
    );
    let text = m.body.replace("\r\n", "\n").replace('\n', "\r\n");
    block(&mut out, text.as_bytes());
    for file in &m.files {
        let name = encoded(&file.name);
        out.push_str(&format!("\r\n--{token}\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment;\r\n filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n"));
        block(&mut out, &file.data);
    }
    if !m.files.is_empty() {
        out.push_str(&format!("\r\n--{token}--\r\n"));
    }
    if out.len() > MAX_MESSAGE {
        return Err("El correo codificado supera 32 MiB".into());
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let m = Mail {
            sender: "ana@example.org".into(),
            to: "bea@example.org".into(),
            subject: "Árbol 🐦 ".repeat(20),
            body: "Mañana\n¡Hasta luego!".into(),
            files: vec![Attachment {
                name: "guía.pdf".into(),
                data: vec![0, 255, 1, 2],
            }],
            ..Mail::default()
        };
        let result = parse(&compose(&m).unwrap()).unwrap();
        assert_eq!(result.subject.trim(), m.subject.trim());
        assert_eq!(result.body.trim(), m.body);
        assert_eq!(result.files[0].name, "guía.pdf");
        assert_eq!(result.files[0].data, m.files[0].data);
        assert_eq!(result.sender, m.sender);
        assert!(result.date > 0);
    }
    #[test]
    fn rejects_injection() {
        assert!(!valid_address("a@b\r\nBcc: other@site"));
        assert!(
            compose(&Mail {
                subject: "hey\nBcc: other@site".into(),
                ..Mail::default()
            })
            .is_err()
        );
    }
    #[test]
    fn html_is_text() {
        let m=parse(b"Subject: HTML\r\nContent-Type: text/html\r\n\r\n<p>Hello &amp; goodbye</p><img src='http://example.org'>").unwrap();
        assert!(m.body.contains("Hello & goodbye"), "{m:?}");
        assert!(!m.body.contains("example.org"));
    }
}

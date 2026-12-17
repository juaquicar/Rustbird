//! Evolution's MIME library decodes incoming mail. HTML remains untrusted source.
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
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub html: Option<String>,
    pub message_id: String,
    pub reply_to: String,
    pub parent: String,
    pub date: i64,
    pub expunged: bool,
    pub read: bool,
    pub starred: bool,
    pub files: Vec<Attachment>,
}

#[derive(Debug)]
pub struct ParseError(String);
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

pub fn parse(input: &[u8]) -> Result<Mail> {
    parse_inner(input).map_err(|e| ParseError(e.to_string()).into())
}
fn parse_inner(input: &[u8]) -> Result<Mail> {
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

/// Keep public To/Cc roles. Reply-To takes the sender's place when present.
pub fn reply_all(original: &Mail, own: &str) -> Result<(String, String)> {
    let target = if original.reply_to.trim().is_empty() {
        &original.sender
    } else {
        &original.reply_to
    };
    let mut seen = std::collections::HashSet::from([address(own).to_ascii_lowercase()]);
    let mut unique = |addr: &String| seen.insert(addr.to_ascii_lowercase());
    let mut to = camel::addresses(target)?;
    to.extend(camel::addresses(&original.to)?);
    to.retain(&mut unique);
    let mut cc = camel::addresses(&original.cc)?;
    cc.retain(unique);
    if to.is_empty() {
        if cc.is_empty() {
            return Err("No hay otros destinatarios válidos".into());
        }
        to.push(cc.remove(0));
    }
    let count = to.len() + cc.len();
    let (to, cc) = (to.join(", "), cc.join(", "));
    if count > 100 || to.len() > 4000 || cc.len() > 4000 {
        return Err("Demasiados destinatarios para responder a todos".into());
    }
    Ok((to, cc))
}

pub(crate) fn encoded(s: &str) -> String {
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

pub(crate) fn text_part(out: &mut String, subtype: &str, body: &str) {
    out.push_str(&format!(
        "Content-Type: text/{subtype}; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n"
    ));
    let text = body.replace("\r\n", "\n").replace('\n', "\r\n");
    block(out, text.as_bytes());
}

fn fold_list(s: &str) -> String {
    s.split([',', ';'])
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(",\r\n ")
}

/// The local copy may have a leading Bcc field. Only wire() goes to SMTP DATA.
pub struct Outgoing {
    local: Vec<u8>,
    start: usize,
    envelope: String,
}
impl Outgoing {
    pub fn new(m: &Mail) -> Result<Self> {
        let mut local = compose(m)?;
        let mut start = 0;
        if !m.bcc.trim().is_empty() {
            let private = format!("Bcc: {}\r\n", fold_list(&m.bcc));
            start = private.len();
            local.splice(0..0, private.bytes());
        }
        if local.len() > MAX_MESSAGE {
            return Err("El correo supera 32 MiB".into());
        }
        let envelope = [m.to.as_str(), m.cc.as_str(), m.bcc.as_str()]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(",");
        Ok(Self {
            local,
            start,
            envelope,
        })
    }
    pub fn recipients(&self) -> Result<Vec<&str>> {
        let mut unique = std::collections::HashSet::new();
        Ok(recipients(&self.envelope)?
            .into_iter()
            .filter(|s| unique.insert(*s))
            .collect())
    }
    pub fn local(&self) -> &[u8] {
        &self.local
    }
    pub fn wire(&self) -> &[u8] {
        &self.local[self.start..]
    }
}

// Serialize the public headers and MIME body once.
pub fn compose(m: &Mail) -> Result<Vec<u8>> {
    if [&m.sender, &m.to, &m.cc, &m.bcc, &m.subject, &m.parent]
        .iter()
        .any(|v| v.chars().any(char::is_control) || v.len() > 4096)
    {
        return Err("Cabecera no válida".into());
    }
    if m.body
        .len()
        .saturating_add(m.html.as_ref().map_or(0, String::len))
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
    let to = fold_list(&m.to);
    let mut out = format!(
        "Date: {}\r\nMessage-ID: <{token}@rustbird.local>\r\nFrom: {}\r\nTo: {to}\r\nSubject: {}\r\nMIME-Version: 1.0\r\n",
        now.format(&Rfc2822)?,
        m.sender,
        encoded(&m.subject)
    );
    if !m.cc.trim().is_empty() {
        out.push_str(&format!("Cc: {}\r\n", fold_list(&m.cc)));
    }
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
    if let Some(html) = &m.html {
        let boundary = format!("alt-{token}");
        out.push_str(&format!(
            "Content-Type: multipart/alternative; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n"
        ));
        let fallback;
        let plain = if m.body.is_empty() {
            fallback = camel::html_text(html.as_bytes());
            &fallback
        } else {
            &m.body
        };
        text_part(&mut out, "plain", plain);
        out.push_str(&format!("\r\n--{boundary}\r\n"));
        text_part(&mut out, "html", html);
        out.push_str(&format!("\r\n--{boundary}--\r\n"));
    } else {
        text_part(&mut out, "plain", &m.body);
    }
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
    fn private_copy_is_not_part_of_data() {
        let m = Mail {
            sender: "ana@example.org".into(),
            to: "bea@example.org".into(),
            cc: "luis@example.org".into(),
            bcc: "hidden@example.org, z@example.org, bea@example.org".into(),
            body: "hola".into(),
            ..Mail::default()
        };
        let out = Outgoing::new(&m).unwrap();
        assert_eq!(
            out.recipients().unwrap(),
            [
                "bea@example.org",
                "luis@example.org",
                "hidden@example.org",
                "z@example.org"
            ]
        );
        let wire = std::str::from_utf8(out.wire()).unwrap();
        assert!(!wire.contains("hidden@example.org"));
        assert!(!wire.contains("Bcc:"));
        assert!(wire.contains("Cc: luis@example.org"));
        let local = parse(out.local()).unwrap();
        assert!(local.bcc.contains("hidden@example.org"));
        assert_eq!(local.cc, m.cc);
        assert_eq!(parse(out.wire()).unwrap().message_id, local.message_id);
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
    fn html_only_has_searchable_text() {
        let m=parse(b"Subject: HTML\r\nContent-Type: text/html\r\n\r\n<p>Hello &amp; goodbye</p><img src='http://example.org'>").unwrap();
        assert!(m.body.contains("Hello & goodbye"), "{m:?}");
        assert!(!m.body.contains("example.org"));
        assert!(m.html.unwrap().starts_with("<p>Hello &amp;"));
    }

    #[test]
    fn alternative_keeps_both_parts_with_or_without_attachments() {
        let mut m = Mail {
            sender: "uno@example.org".into(),
            to: "dos@example.org".into(),
            cc: "tres@example.org".into(),
            bcc: "oculto@example.org".into(),
            subject: "Reunión".into(),
            body: "Texto plano\npara buscar".into(),
            html: Some("<p>Mensaje <b>con formato</b></p>\n<p>¡Hola!</p>".into()),
            ..Mail::default()
        };
        for attached in [false, true] {
            if attached {
                m.files.push(Attachment {
                    name: "test.html".into(),
                    data: b"<i>adjunto</i>".to_vec(),
                });
            }
            let out = Outgoing::new(&m).unwrap();
            let wire = std::str::from_utf8(out.wire()).unwrap();
            assert_eq!(wire.contains("multipart/mixed"), attached);
            assert!(wire.contains("multipart/alternative"));
            assert!(!wire.contains("oculto@example.org"));
            let local = parse(out.local()).unwrap();
            assert_eq!(local.bcc, m.bcc);
            let read = parse(out.wire()).unwrap();
            assert_eq!(read.subject, m.subject);
            assert_eq!(read.cc, m.cc);
            assert_eq!(read.body, m.body);
            assert_eq!(read.html, m.html);
            assert_eq!(read.files.len(), m.files.len());
            if attached {
                assert_eq!(read.files[0].data, m.files[0].data);
            }
        }
    }

    #[test]
    fn html_draft_gets_a_plain_alternative() {
        let m = Mail {
            html: Some("<p>Prueba <strong>HTML</strong></p>".into()),
            ..Mail::default()
        };
        let read = parse(&compose(&m).unwrap()).unwrap();
        assert!(read.body.contains("Prueba HTML"));
        assert_eq!(read.html, m.html);
    }

    #[test]
    fn reply_all_uses_public_addresses_and_respects_reply_to() {
        let m = Mail {
            sender: "Autor <autor@example.org>".into(),
            reply_to: "\"García, Ana\" <Ana@example.org>, Grupo: uno@example.org, dos@example.org;"
                .into(),
            to: "\"Pérez, Luis\" <luis@example.org>, Yo <YO@example.org>, ana@example.org".into(),
            cc: "LUIS@example.org, inválido, tres@example.org, uno@example.org".into(),
            bcc: "oculto@example.org".into(),
            ..Mail::default()
        };
        let (to, cc) = reply_all(&m, "yo@example.org").unwrap();
        assert_eq!(
            to,
            "Ana@example.org, uno@example.org, dos@example.org, luis@example.org"
        );
        assert_eq!(cc, "tres@example.org");
    }

    #[test]
    fn reply_all_omits_self_and_rejects_bad_headers() {
        let mut m = Mail {
            sender: "Yo <yo@example.org>".into(),
            to: "Yo <YO@example.org>".into(),
            bcc: "oculto@example.org".into(),
            ..Mail::default()
        };
        assert!(reply_all(&m, "yo@example.org").is_err());
        m.cc = "a@example.org, b@example.org".into();
        assert_eq!(
            reply_all(&m, "yo@example.org").unwrap(),
            ("a@example.org".into(), "b@example.org".into())
        );
        m.to = "otro@example.org\r\nBcc: oculto@example.org".into();
        assert!(reply_all(&m, "yo@example.org").is_err());
    }

    #[test]
    fn parent_falls_back_to_last_reference() {
        let refs =
            "References: <first@example.org> <second@example.org>\r\n\t<last@example.org>\r\n";
        let reply = parse(format!("{refs}\r\nHola").as_bytes()).unwrap();
        assert_eq!(reply.parent, "last@example.org");
        let reply =
            parse(format!("{refs}In-Reply-To: <direct@example.org>\r\n\r\nHola").as_bytes())
                .unwrap();
        assert_eq!(reply.parent, "direct@example.org");
    }

    #[test]
    fn encoded_display_names_cannot_add_recipients() {
        let m = parse(b"From: =?UTF-8?Q?otro=40example.org=2C_Ana?= <ana@example.org>\r\nTo: yo@example.org\r\n\r\nHola").unwrap();
        assert_eq!(
            reply_all(&m, "yo@example.org").unwrap().0,
            "ana@example.org"
        );
    }
}

//! A mailto link may prefill a plain draft. It cannot supply an identity,
//! hidden recipients, attachments or sending instructions.
use crate::{
    Result,
    mail::{Mail, recipients},
};

fn decode(raw: &str) -> Result<String> {
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let mut hex = || {
                bytes
                    .next()
                    .and_then(|b| char::from(b).to_digit(16))
                    .ok_or("Escape no válido en el enlace de correo")
            };
            decoded.push((hex()? * 16 + hex()?) as u8);
        } else {
            // In mailto, '+' is an ordinary character, including in addresses.
            decoded.push(c);
        }
    }
    String::from_utf8(decoded).map_err(|_| "El enlace de correo no contiene UTF-8 válido".into())
}

fn add(target: &mut String, value: &str, count: &mut usize) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    let list = recipients(value)?;
    *count += list.len();
    if !target.is_empty() {
        target.push_str(", ");
    }
    target.push_str(&list.join(", "));
    if *count > 100 || target.len() > 4000 {
        return Err("Demasiados destinatarios en el enlace de correo".into());
    }
    Ok(())
}

pub fn parse(uri: &str) -> Result<Mail> {
    if uri.len() > 64 * 1024 || uri.contains('#') || uri.contains(char::is_control) {
        return Err("Enlace de correo demasiado largo o no válido".into());
    }
    let (scheme, rest) = uri.split_once(':').ok_or("Falta el esquema mailto")?;
    if !scheme.eq_ignore_ascii_case("mailto") || rest.starts_with("//") {
        return Err("Se esperaba un enlace mailto".into());
    }
    let (path, fields) = rest.split_once('?').unwrap_or((rest, ""));
    let mut mail = Mail::default();
    let mut count = 0;
    let mut subject = None;
    let mut body = None;
    // Split first, then decode each component exactly once. Escaped '&' and '='
    // are data and cannot introduce additional fields.
    let params = fields
        .split('&')
        .filter(|field| !field.is_empty())
        .map(|field| {
            field
                .split_once('=')
                .ok_or("Falta el valor de un campo del enlace de correo")
        });
    for pair in std::iter::once(Ok(("to", path))).chain(params) {
        let (key, value) = pair?;
        let key = decode(key)?.to_ascii_lowercase();
        let value = decode(value)?;
        if key != "body"
            && value.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(
                "La cabecera del enlace contiene un salto de línea o carácter de control".into(),
            );
        }
        match key.as_str() {
            "to" => add(&mut mail.to, &value, &mut count)?,
            "cc" => add(&mut mail.cc, &value, &mut count)?,
            "subject" if subject.is_none() => {
                if value.encode_utf16().count() > 998 {
                    return Err("El asunto del enlace es demasiado largo".into());
                }
                subject = Some(value);
            }
            "body" if body.is_none() => {
                if value.contains(|c: char| c.is_control() && !matches!(c, '\r' | '\n' | '\t')) {
                    return Err("El cuerpo del enlace contiene caracteres de control".into());
                }
                body = Some(value.replace("\r\n", "\n").replace('\r', "\n"));
            }
            _ => return Err("Campo repetido o no permitido en el enlace de correo".into()),
        }
    }
    mail.subject = subject.unwrap_or_default();
    mail.body = body.unwrap_or_default();
    Ok(mail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefill_plain_draft_without_converting_plus_or_decoding_twice() {
        let m = parse(concat!(
            "MAILTO:ana+test%40example.org,bea@example.org?to=cuatro@example.org",
            "&CC=c%2Bd@example.org&subject=Caf%C3%A9%20%26%20C++",
            "&body=Hola%0D%0A%3Cb%3EPrueba%3C%2Fb%3E%26cc%3Da%2520b"
        ))
        .unwrap();
        assert_eq!(
            m.to,
            "ana+test@example.org, bea@example.org, cuatro@example.org"
        );
        assert_eq!(m.cc, "c+d@example.org");
        assert_eq!(m.subject, "Café & C++");
        assert_eq!(m.body, "Hola\n<b>Prueba</b>&cc=a%20b");
        assert!(m.bcc.is_empty() && m.sender.is_empty() && m.files.is_empty() && m.html.is_none());
        assert_eq!(parse("mailto:?subject=Hola").unwrap().subject, "Hola");
        assert!(parse("mailto:").unwrap().to.is_empty());
    }

    #[test]
    fn reject_hidden_recipients_attachments_and_injected_headers() {
        for uri in [
            "https://example.org",
            "mailto://ana@example.org",
            "mailto:ana@example.org#fragmento",
            "mailto:?BCC=hidden@example.org",
            "mailto:?%62cc=hidden@example.org",
            "mailto:?from=ana@example.org",
            "mailto:?attach=file:///nada",
            "mailto:?X-Test=true",
            "mailto:?body=ok&body=dos",
            "mailto:?subject=&Subject=dos",
            "mailto:?subject=Hola%0d%0aBcc%3Ahidden@example.org",
            "mailto:a@example.org%0A",
            "mailto:?cc=%0Db@example.org",
            "mailto:?body=%00",
            "mailto:?body=%ff",
            "mailto:?subject=%",
            "mailto:?body=%z1",
            "mailto:?subject=hola\ncc=otro@example.org",
            "mailto:sin-arroba",
        ] {
            assert!(parse(uri).is_err(), "{uri}");
        }
    }

    #[test]
    fn never_truncate_an_oversized_link_or_list() {
        assert!(parse(&format!("mailto:?body={}", "a".repeat(65536))).is_err());
        assert!(parse(&format!("mailto:?subject={}", "🐦".repeat(500))).is_err());
        let to = vec!["a@example.org"; 100].join(",");
        assert!(parse(&format!("mailto:{to}?cc=b@example.org")).is_err());
    }
}

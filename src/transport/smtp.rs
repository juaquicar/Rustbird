use super::{Account, Result, TOKEN_REJECTED, command, line};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::{BufRead, BufReader, Read, Write};

struct Reply {
    code: u16,
    lines: Vec<String>,
}

impl Reply {
    fn expect(self, code: u16) -> Result<Self> {
        if self.code == code {
            return Ok(self);
        }
        let reason = match self.code {
            421 | 450..=452 | 454 => "Servidor temporalmente no disponible",
            530 | 534 | 535 => {
                "Autenticación rechazada. Revisa la cuenta y la contraseña de sesión"
            }
            550..=554 => "El servidor ha rechazado la entrega",
            _ => "El servidor ha rechazado la operación",
        };
        Err(format!("SMTP {} · {reason}", self.code).into())
    }
}

fn reply(io: &mut impl BufRead) -> Result<Reply> {
    let mut lines = Vec::new();
    let mut previous = None;
    for _ in 0..100 {
        let s = line(io, 4096)?;
        let code = s
            .get(..3)
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|n| (200..=599).contains(n))
            .ok_or("Código SMTP incorrecto")?;
        let more = match s.as_bytes().get(3) {
            Some(b'-') => true,
            Some(b' ') | None => false,
            _ => return Err("Separador SMTP incorrecto".into()),
        };
        if previous.replace(code).is_some_and(|last| last != code) {
            return Err("Respuesta SMTP incoherente".into());
        }
        lines.push(s.get(4..).unwrap_or_default().to_ascii_uppercase());
        if !more {
            return Ok(Reply { code, lines });
        }
    }
    Err("Respuesta SMTP excesiva".into())
}

pub(super) fn greeting(io: &mut impl BufRead) -> Result<()> {
    reply(io)?.expect(220)?;
    Ok(())
}

fn smtp(io: &mut BufReader<impl Read + Write>, cmd: &str, code: u16) -> Result<Reply> {
    command(io, cmd)?;
    reply(io)?.expect(code)
}

fn ehlo(io: &mut BufReader<impl Read + Write>) -> Result<Vec<String>> {
    Ok(smtp(io, "EHLO rustbird.local", 250)?.lines)
}

pub(super) fn starttls(io: &mut BufReader<impl Read + Write>) -> Result<()> {
    if !ehlo(io)?.iter().any(|s| s.trim_end() == "STARTTLS") {
        return Err(
            "SMTP no ofrece STARTTLS. Se canceló la conexión sin enviar credenciales".into(),
        );
    }
    smtp(io, "STARTTLS", 220).map_err(|_| "El servidor SMTP no aceptó STARTTLS")?;
    Ok(())
}

fn authenticate(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    capabilities: &[String],
) -> Result<()> {
    let auth: Vec<_> = capabilities
        .iter()
        .filter_map(|s| s.strip_prefix("AUTH ").or_else(|| s.strip_prefix("AUTH=")))
        .flat_map(str::split_ascii_whitespace)
        .collect();
    if account.oauth && !auth.contains(&"XOAUTH2") {
        return Err("El servidor SMTP no ofrece XOAUTH2".into());
    }
    if account.oauth || auth.contains(&"PLAIN") {
        let auth = if account.oauth {
            "AUTH XOAUTH2"
        } else {
            "AUTH PLAIN"
        };
        let token = account.sasl_response();
        let separate = token.len() + auth.len() + 3 > 512;
        if separate {
            command(io, auth)?;
            let challenge = reply(io)?;
            if challenge.code != 334 || !challenge.lines.iter().all(|s| s.is_empty()) {
                return Err(if account.oauth {
                    TOKEN_REJECTED
                } else {
                    "El servidor SMTP rechazó AUTH PLAIN"
                }
                .into());
            }
            command(io, &token)?;
        } else {
            command(io, &format!("{auth} {token}"))?;
        }
        let result = reply(io)?;
        if account.oauth && result.code != 235 {
            if result.code == 334 {
                command(io, "")?;
            }
            return Err(TOKEN_REJECTED.into());
        }
        if !separate && result.code == 334 && result.lines.iter().all(|s| s.is_empty()) {
            smtp(io, &token, 235)?;
        } else {
            result.expect(235)?;
        }
    } else if auth.contains(&"LOGIN") {
        smtp(io, "AUTH LOGIN", 334)?;
        smtp(io, &STANDARD.encode(&account.email), 334)?;
        smtp(io, &STANDARD.encode(&account.password), 235)?;
    } else {
        return Err("Se necesita AUTH PLAIN o LOGIN por TLS".into());
    }
    Ok(())
}

pub(super) fn send(
    io: &mut BufReader<impl Read + Write>,
    account: &Account,
    recipients: &[&str],
    raw: &[u8],
) -> Result<()> {
    // Always negotiate fresh capabilities inside TLS, including after STARTTLS.
    let cap = ehlo(io)?;
    if let Some(limit) = cap
        .iter()
        .find_map(|s| s.strip_prefix("SIZE ")?.trim().parse::<usize>().ok())
        && limit != 0
        && raw.len() > limit
    {
        return Err(format!("El correo supera el límite SMTP de {limit} bytes").into());
    }
    authenticate(io, account, &cap)?;
    smtp(io, &format!("MAIL FROM:<{}>", account.email), 250)?;
    for rcpt in recipients {
        command(io, &format!("RCPT TO:<{rcpt}>"))?;
        let result = reply(io)?;
        if !matches!(result.code, 251 | 252) {
            result.expect(250)?;
        }
    }
    smtp(io, "DATA", 354)?;
    // The composer emits CRLF. Forward contiguous chunks without duplicating
    // attachments in memory, escaping every line that starts with a dot.
    let stream = io.get_mut();
    let mut start = 0;
    let mut pos = 0;
    for part in raw.split_inclusive(|&v| v == b'\n') {
        if part.starts_with(b".") {
            stream.write_all(&raw[start..pos])?;
            stream.write_all(b".")?;
            start = pos;
        }
        pos += part.len();
    }
    stream.write_all(&raw[start..])?;
    if !raw.ends_with(b"\r\n") {
        stream.write_all(b"\r\n")?;
    }
    // A disconnect during/after the terminator is ambiguous. Never retry
    // automatically, as the server might already have accepted the message.
    let result = command(io, ".").and_then(|_| reply(io)).map_err(|e| {
        format!("Entrega sin confirmar. Comprueba el servidor antes de reintentar ({e})")
    })?;
    result.expect(250)?;
    let _ = command(io, "QUIT");
    Ok(())
}

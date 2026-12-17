//! ABI boundary for libcamel 64. Parts, headers and content types are borrowed
//! from the root message; only new objects and newly allocated strings are freed.
use super::{Attachment, Mail};
use crate::Result;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
type P = *mut c_void;
type Str = *const c_char;
#[repr(C)]
struct Bytes {
    data: *const u8,
    len: u32,
}
#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_free(p: P);
}
#[link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_object_unref(o: P);
    fn g_type_check_instance_is_a(o: P, t: usize) -> i32;
}
#[link(name = "libcamel-1.2.so.64", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn camel_stream_mem_new_with_buffer(buf: *const u8, len: usize) -> P;
    fn camel_stream_mem_new() -> P;
    fn camel_stream_mem_get_byte_array(s: P) -> *const Bytes;
    fn camel_mime_message_new() -> P;
    fn camel_data_wrapper_construct_from_stream_sync(o: P, s: P, c: P, e: P) -> i32;
    fn camel_data_wrapper_decode_to_stream_sync(o: P, s: P, c: P, e: P) -> isize;
    fn camel_mime_message_get_subject(o: P) -> Str;
    fn camel_mime_message_get_date(o: P, offset: *mut i32) -> i64;
    fn camel_medium_get_header(o: P, key: Str) -> Str;
    fn camel_header_decode_string(s: Str, charset: Str) -> *mut c_char;
    fn camel_internet_address_new() -> P;
    fn camel_address_decode(o: P, header: Str) -> i32;
    fn camel_internet_address_get(o: P, index: i32, name: *mut Str, address: *mut Str) -> i32;
    fn camel_medium_get_content(o: P) -> P;
    fn camel_multipart_get_type() -> usize;
    fn camel_multipart_get_number(o: P) -> u32;
    fn camel_multipart_get_part(o: P, i: u32) -> P;
    fn camel_mime_part_get_filename(o: P) -> Str;
    fn camel_mime_part_get_disposition(o: P) -> Str;
    fn camel_mime_part_get_content_type(o: P) -> P;
    fn camel_content_type_is(o: P, kind: Str, sub: Str) -> i32;
    fn camel_content_type_param(o: P, key: Str) -> Str;
    fn camel_mime_filter_html_new() -> P;
    fn camel_mime_filter_filter(
        o: P,
        input: *mut u8,
        len: usize,
        pre: usize,
        output: *mut *mut u8,
        out_len: *mut usize,
        out_pre: *mut usize,
    );
}
struct Object(P);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) }
    }
}
unsafe fn copy(p: Str) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }
            .to_string_lossy()
            .trim()
            .replace(['\r', '\n'], " ")
    }
}

/// Copy the names and addresses before releasing the owning object.
fn mailboxes(header: &str) -> Result<Vec<(String, String)>> {
    // Camel 64 can consume the last member of a group as the name of the
    // terminating semicolon. Separate it as a mailbox, preserving quoted names.
    let mut raw = header.as_bytes().to_vec();
    if header.contains(';') {
        let mut quoted = false;
        let mut escaped = false;
        for ch in &mut raw {
            if escaped {
                escaped = false;
            } else if *ch == b'\\' {
                escaped = true;
            } else if *ch == b'"' {
                quoted = !quoted;
            } else if !quoted && *ch == b';' {
                *ch = b',';
            }
        }
    }
    let raw = CString::new(raw)?;
    let mut result = Vec::new();
    unsafe {
        let list = Object(camel_internet_address_new());
        let count = camel_address_decode(list.0, raw.as_ptr());
        if count < 0 {
            return Err("No se pudieron leer las direcciones".into());
        }
        for i in 0..count {
            let (mut name, mut addr) = (null(), null());
            if camel_internet_address_get(list.0, i, &mut name, &mut addr) != 0 {
                result.push((copy(name), copy(addr)));
            }
        }
    }
    Ok(result)
}

pub(super) fn addresses(header: &str) -> Result<Vec<String>> {
    if header.trim().is_empty() {
        return Ok(Vec::new());
    }
    if header.contains(['\r', '\n', '\0']) {
        return Err("Cabecera de direcciones no válida".into());
    }
    Ok(mailboxes(header)?
        .into_iter()
        .map(|(_, addr)| addr)
        .filter(|addr| super::valid_address(addr))
        .collect())
}

pub(super) fn html_text(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    unsafe {
        let data = &mut [b"<html><body>".as_slice(), data, b"</body></html>"].concat();
        let filter = Object(camel_mime_filter_html_new());
        let (mut output, mut len, mut pre) = (null_mut(), 0, 0);
        camel_mime_filter_filter(
            filter.0,
            data.as_mut_ptr(),
            data.len(),
            0,
            &mut output,
            &mut len,
            &mut pre,
        );
        if len == 0 || output.is_null() {
            return String::new();
        }
        String::from_utf8_lossy(std::slice::from_raw_parts(output, len)).into_owned()
    }
}

pub(super) fn parse(raw: &[u8]) -> Result<Mail> {
    unsafe {
        let input = Object(camel_stream_mem_new_with_buffer(raw.as_ptr(), raw.len()));
        let msg = Object(camel_mime_message_new());
        if camel_data_wrapper_construct_from_stream_sync(msg.0, input.0, null_mut(), null_mut())
            == 0
        {
            return Err("No se pudo interpretar el correo".into());
        }
        let header = |key: &CStr| {
            let p = camel_medium_get_header(msg.0, key.as_ptr());
            if p.is_null() {
                return String::new();
            }
            let decoded = camel_header_decode_string(p, null());
            let s = copy(decoded);
            g_free(decoded.cast());
            s
        };
        let address_header = |key: &CStr| {
            let p = camel_medium_get_header(msg.0, key.as_ptr());
            let raw = copy(p);
            if !raw.contains("=?") {
                return raw;
            }
            // Decode encoded words in their original context. A comma in a
            // display name must not create another recipient on reply.
            let Ok(entries) = mailboxes(&raw) else {
                return raw;
            };
            entries
                .into_iter()
                .map(|(name, addr)| {
                    if name.is_empty() {
                        addr
                    } else {
                        let name = name.replace('\\', "\\\\").replace('"', "\\\"");
                        format!("\"{name}\" <{addr}>")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let status = u32::from_str_radix(&header(c"X-Mozilla-Status"), 16).unwrap_or(0);
        let mut parent = header(c"In-Reply-To");
        if parent.is_empty() {
            parent = header(c"References");
        }
        let parent = parent
            .rsplit_once('<')
            .and_then(|(_, id)| id.split_once('>'))
            .map(|(id, _)| id)
            .or_else(|| parent.split_ascii_whitespace().last())
            .unwrap_or_default()
            .trim();
        let mut m = Mail {
            sender: address_header(c"From"),
            to: address_header(c"To"),
            cc: address_header(c"Cc"),
            bcc: header(c"Bcc"),
            subject: copy(camel_mime_message_get_subject(msg.0)),
            message_id: header(c"Message-ID").trim_matches(['<', '>']).to_owned(),
            reply_to: address_header(c"Reply-To"),
            parent: parent.to_owned(),
            date: camel_mime_message_get_date(msg.0, null_mut()),
            expunged: status & 8 != 0,
            read: status & 1 != 0 || header(c"Status").contains('R'),
            starred: status & 4 != 0,
            ..Mail::default()
        };
        let mut parts = vec![msg.0];
        let mut visited = 0;
        while let Some(part) = parts.pop() {
            visited += 1;
            if part.is_null() || visited > 2048 {
                return Err("Estructura MIME no admitida".into());
            }
            let content = camel_medium_get_content(part);
            if content.is_null() {
                continue;
            }
            if g_type_check_instance_is_a(content, camel_multipart_get_type()) != 0 {
                let count = camel_multipart_get_number(content);
                if count > 2048 || parts.len() + count as usize > 2048 {
                    return Err("Demasiadas partes MIME".into());
                }
                parts.extend(
                    (0..count)
                        .rev()
                        .map(|i| camel_multipart_get_part(content, i)),
                );
                continue;
            }
            let ty = camel_mime_part_get_content_type(part);
            if ty.is_null() {
                continue;
            }
            let name = copy(camel_mime_part_get_filename(part));
            let plain = camel_content_type_is(ty, c"text".as_ptr(), c"plain".as_ptr()) != 0;
            let is_html = camel_content_type_is(ty, c"text".as_ptr(), c"html".as_ptr()) != 0;
            let file = !name.is_empty()
                || (!plain && !is_html)
                || copy(camel_mime_part_get_disposition(part)).eq_ignore_ascii_case("attachment");
            if !file && ((plain && !m.body.is_empty()) || (is_html && m.html.is_some())) {
                continue;
            }
            let out = Object(camel_stream_mem_new());
            if camel_data_wrapper_decode_to_stream_sync(content, out.0, null_mut(), null_mut()) < 0
            {
                return Err("Contenido MIME no válido".into());
            }
            let buf = &*camel_stream_mem_get_byte_array(out.0);
            let bytes = if buf.len == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(buf.data, buf.len as usize)
            };
            if file {
                let clean = name
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("")
                    .trim_matches('.');
                let name = if clean.is_empty() {
                    format!("adjunto-{}.bin", m.files.len() + 1)
                } else {
                    clean.to_string()
                };
                m.files.push(Attachment {
                    name,
                    data: bytes.to_vec(),
                });
            } else {
                let charset = copy(camel_content_type_param(ty, c"charset".as_ptr()));
                let enc = encoding_rs::Encoding::for_label(charset.as_bytes())
                    .unwrap_or(encoding_rs::UTF_8);
                let text = enc.decode(bytes).0.replace("\r\n", "\n").replace('\0', "�");
                if plain {
                    m.body = text
                } else {
                    m.html = Some(text)
                }
            }
        }
        if m.body.is_empty()
            && let Some(s) = &m.html
        {
            m.body = html_text(s.as_bytes())
        }
        Ok(m)
    }
}

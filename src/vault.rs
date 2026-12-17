//! Secret Service adapter. Only opaque IDs bound to the profile, login method
//! and endpoints go into attributes. No secrets go through a command line.
use crate::Result;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
type Ptr = *mut c_void;
type Str = *const c_char;
#[link(name = "libsecret-1.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn secret_schema_new(name: Str, flags: i32, ...) -> Ptr;
    fn secret_schema_unref(schema: Ptr);
    fn secret_password_lookup_sync(schema: Ptr, cancel: Ptr, error: *mut Ptr, ...) -> *mut c_char;
    fn secret_password_store_sync(
        schema: Ptr,
        collection: Str,
        label: Str,
        password: Str,
        cancel: Ptr,
        error: *mut Ptr,
        ...
    ) -> i32;
    fn secret_password_clear_sync(schema: Ptr, cancel: Ptr, error: *mut Ptr, ...) -> i32;
    fn secret_password_free(p: *mut c_char);
}
#[link(name = "libgio-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_cancellable_new() -> Ptr;
    fn g_cancellable_cancel(p: Ptr);
}
#[link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_object_unref(o: Ptr);
}
#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_error_free(p: Ptr);
}

pub enum Action {
    Read,
    Write(String),
    Clear,
}
struct Cancel(Ptr);
// GCancellable is thread safe. The last Arc releases the only GObject reference.
unsafe impl Send for Cancel {}
unsafe impl Sync for Cancel {}
impl Drop for Cancel {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0) }
    }
}

const UNAVAILABLE: &str =
    "No se ha podido acceder al llavero de Ubuntu. Comprueba que esté disponible y desbloqueado.";
fn request(key: String, action: Action, cancel: Arc<Cancel>) -> Result<Option<String>> {
    let key = CString::new(key)?;
    let data = if let Action::Write(ref value) = action {
        Some(CString::new(value.as_str())?)
    } else {
        None
    };
    let mut error: Ptr = null_mut();
    let attr = c"slot".as_ptr();
    let end = null::<c_char>();
    // libsecret accepts a NULL-terminated list of name/type pairs (string = 0)
    // for the schema, and name/value pairs for each password operation.
    unsafe {
        let schema = secret_schema_new(c"org.rustbird.Mail".as_ptr(), 0, attr, 0i32, end);
        if schema.is_null() {
            return Err(UNAVAILABLE.into());
        }
        let mut output = None;
        let ok = match action {
            Action::Read => {
                let p = secret_password_lookup_sync(
                    schema,
                    cancel.0,
                    &mut error,
                    attr,
                    key.as_ptr(),
                    end,
                );
                if !p.is_null() {
                    output = Some(CStr::from_ptr(p).to_string_lossy().into_owned());
                    secret_password_free(p);
                }
                true
            }
            Action::Write(_) => {
                secret_password_store_sync(
                    schema,
                    null(),
                    c"Rustbird".as_ptr(),
                    data.as_ref().unwrap().as_ptr(),
                    cancel.0,
                    &mut error,
                    attr,
                    key.as_ptr(),
                    end,
                ) != 0
            }
            Action::Clear => {
                secret_password_clear_sync(schema, cancel.0, &mut error, attr, key.as_ptr(), end);
                true
            }
        };
        secret_schema_unref(schema);
        if !error.is_null() {
            g_error_free(error);
            return Err(UNAVAILABLE.into());
        }
        if !ok {
            return Err(UNAVAILABLE.into());
        }
        Ok(output)
    }
}

/// Keep the desktop responsive even if a keyring prompt is waiting for input.
pub fn run(
    slot: String,
    action: Action,
    mut progress: impl FnMut(bool) -> bool,
) -> Result<Option<String>> {
    let cancel = Arc::new(Cancel(unsafe { g_cancellable_new() }));
    let token = cancel.clone();
    let job = std::thread::spawn(move || request(slot, action, token));
    let start = Instant::now();
    let mut shown = false;
    while !job.is_finished() {
        std::thread::sleep(Duration::from_millis(25));
        if start.elapsed() > Duration::from_millis(150) {
            shown = true;
            if start.elapsed() > Duration::from_secs(60) || !progress(true) {
                unsafe { g_cancellable_cancel(cancel.0) };
                progress(false);
                return Err("Acceso al llavero cancelado".into());
            }
        }
    }
    if shown {
        progress(false);
    }
    job.join()
        .map_err(|_| "Falló la comunicación con el llavero")?
}

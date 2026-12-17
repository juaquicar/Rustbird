//! Narrow, synchronous interface to Ubuntu's SQLite. Only trusted SQL is prepared.
//! Parameters stay borrowed through the last step and the finalization of the statement.
use crate::Result;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;

type Ptr = *mut c_void;
#[link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn sqlite3_open(name: *const c_char, db: *mut Ptr) -> c_int;
    fn sqlite3_busy_timeout(db: Ptr, ms: c_int) -> c_int;
    fn sqlite3_close(db: Ptr) -> c_int;
    fn sqlite3_errmsg(db: Ptr) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: Ptr,
        sql: *const c_char,
        n: c_int,
        stmt: *mut Ptr,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(stmt: Ptr, i: c_int, data: *const c_char, n: c_int, free: Ptr) -> c_int;
    fn sqlite3_bind_blob(stmt: Ptr, i: c_int, data: *const c_void, n: c_int, free: Ptr) -> c_int;
    fn sqlite3_bind_int64(stmt: Ptr, i: c_int, number: i64) -> c_int;
    fn sqlite3_step(stmt: Ptr) -> c_int;
    fn sqlite3_finalize(stmt: Ptr) -> c_int;
    fn sqlite3_column_text(stmt: Ptr, i: c_int) -> *const u8;
    fn sqlite3_column_int64(stmt: Ptr, i: c_int) -> i64;
    fn sqlite3_column_blob(stmt: Ptr, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: Ptr, i: c_int) -> c_int;
    fn sqlite3_changes(db: Ptr) -> c_int;
    fn sqlite3_last_insert_rowid(db: Ptr) -> i64;
}
pub enum Value<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    Int(i64),
}
pub struct Db(Ptr);
pub struct Row(Ptr);

impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Row {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let path = CString::new(path.as_os_str().as_encoded_bytes())?;
        let mut db = Self(null_mut());
        unsafe {
            let code = sqlite3_open(path.as_ptr(), &mut db.0);
            db.check(code)?;
            db.check(sqlite3_busy_timeout(db.0, 5000))?;
        }
        Ok(db)
    }

    fn check(&self, code: i32) -> Result<()> {
        if code == 0 {
            return Ok(());
        }
        let reason = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) };
        Err(format!("SQLite ({code}) · {}", reason.to_string_lossy()).into())
    }

    pub fn query<T>(
        &self,
        sql: &str,
        params: &[Value],
        mut read: impl FnMut(&Row) -> T,
    ) -> Result<Vec<T>> {
        let mut stmt = null_mut();
        let mut result = Vec::new();
        // SQLITE_STATIC borrows the parameter buffers. Row drops before params can expire.
        unsafe {
            self.check(sqlite3_prepare_v2(
                self.0,
                sql.as_ptr().cast(),
                sql.len().try_into()?,
                &mut stmt,
                null_mut(),
            ))?;
            if stmt.is_null() {
                return Err("Consulta SQL vacía".into());
            }
            let row = Row(stmt);
            for (index, value) in params.iter().enumerate() {
                let i = (index + 1).try_into()?;
                self.check(match value {
                    Value::Text(s) => sqlite3_bind_text(
                        stmt,
                        i,
                        s.as_ptr().cast(),
                        s.len().try_into()?,
                        null_mut(),
                    ),
                    Value::Bytes(b) => sqlite3_bind_blob(
                        stmt,
                        i,
                        b.as_ptr().cast(),
                        b.len().try_into()?,
                        null_mut(),
                    ),
                    Value::Int(n) => sqlite3_bind_int64(stmt, i, *n),
                })?;
            }
            loop {
                match sqlite3_step(stmt) {
                    100 => result.push(read(&row)),
                    101 => break,
                    code => self.check(code)?,
                }
            }
        }
        Ok(result)
    }

    pub fn exec(&self, sql: &str, params: &[Value]) -> Result<i32> {
        self.query(sql, params, |_| ())?;
        Ok(unsafe { sqlite3_changes(self.0) })
    }
    pub fn last_id(&self) -> i64 {
        unsafe { sqlite3_last_insert_rowid(self.0) }
    }
    pub fn write<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        self.exec("BEGIN IMMEDIATE", &[])?;
        let result = operation().and_then(|v| {
            self.exec("COMMIT", &[])?;
            Ok(v)
        });
        if result.is_err() {
            let _ = self.exec("ROLLBACK", &[]);
        }
        result
    }
}
impl Row {
    pub fn int(&self, i: i32) -> i64 {
        unsafe { sqlite3_column_int64(self.0, i) }
    }
    pub fn text(&self, i: i32) -> String {
        unsafe {
            let p = sqlite3_column_text(self.0, i);
            if p.is_null() {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(
                p,
                sqlite3_column_bytes(self.0, i) as usize,
            ))
            .into_owned()
        }
    }
    pub fn bytes(&self, i: i32) -> Vec<u8> {
        unsafe {
            let p = sqlite3_column_blob(self.0, i);
            if p.is_null() {
                return Vec::new();
            }
            std::slice::from_raw_parts(p, sqlite3_column_bytes(self.0, i) as usize).to_vec()
        }
    }
}

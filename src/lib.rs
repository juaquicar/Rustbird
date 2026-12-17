pub mod mail;
mod sqlite;
pub mod store;
pub mod transport;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

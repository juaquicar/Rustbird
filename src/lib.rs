pub mod agenda;
pub mod contacts;
mod conversations;
pub mod feeds;
mod folders;
pub mod mail;
pub mod mailto;
pub mod migration;
pub mod outbox;
pub mod profiles;
pub mod rules;
pub mod saved;
mod sqlite;
pub mod store;
pub mod transport;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

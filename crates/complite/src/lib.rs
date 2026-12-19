//! Async SQLite driver for the `compio` runtime backed by `rusqlite`.
//!
//! [`Database`] connects to a SQLite database and spawns:
//! - a configurable pool of dedicated OS reader threads (each with its own read-only
//!   `rusqlite::Connection`), and
//! - a single dedicated OS writer thread (with a read-write `rusqlite::Connection`).
//!
//! File-backed databases are configured in WAL mode (`PRAGMA journal_mode = WAL`) so reads can
//! proceed concurrently across all reader threads alongside serialized writes.

mod config;
mod error;
mod pool;

pub use config::DatabaseConfig;
pub use error::{Error, OptionalExt, Result};
pub use pool::Database;
pub use rusqlite;

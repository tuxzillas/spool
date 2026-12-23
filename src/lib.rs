// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

pub use spool_core;
pub use spool_core::connect_db;

use compio::fs::DirBuilder;
use complite::DatabaseConfig;
use serde::Deserialize;
use std::path::{Component, Path, PathBuf};

/// Multipart boundaries and headers are part of the HTTP body, not the file payload.
pub const MULTIPART_OVERHEAD_LIMIT_BYTES: u64 = 64 * 1024;

const DEFAULT_MAX_CONNECTIONS: usize = 512;

#[derive(Clone)]
pub struct SpoolState {
    pub db: spool_core::Database,
    pub config: Config,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    #[serde(default)]
    pub database: DatabaseConfig,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub address: String,
    pub max_file_size_bytes: u64,
    pub storage_path: PathBuf,
    /// Extra connections wait until another one closes.
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,
}

fn default_max_connections() -> usize {
    DEFAULT_MAX_CONNECTIONS
}

#[must_use]
pub fn upload_body_limit(max_file_size_bytes: u64) -> u64 {
    max_file_size_bytes.saturating_add(MULTIPART_OVERHEAD_LIMIT_BYTES)
}

/// Loads environment variables from a `.env` file if such exists.
pub fn load_env() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    Ok(())
}

/// Loads the configuration from a `spool.toml` file.
pub async fn load_config() -> Result<Config, Box<dyn std::error::Error>> {
    load_config_from("spool.toml").await
}

/// Loads the configuration from a specific TOML file path.
pub async fn load_config_from(
    path: impl AsRef<Path>,
) -> Result<Config, Box<dyn std::error::Error>> {
    let bytes = compio::fs::read(path.as_ref()).await?;
    Ok(toml::from_str(std::str::from_utf8(&bytes)?)?)
}

/// Ensures the storage directory exists.
pub async fn setup_storage(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    DirBuilder::new().recursive(true).create(path).await?;
    Ok(())
}

/// Resolves a single-segment file key/hash safely inside `storage_path`.
#[must_use]
pub fn resolve_storage_file(storage_path: &Path, key: &str) -> Option<PathBuf> {
    if key.is_empty() || key.contains('/') || key.contains('\\') {
        return None;
    }

    let mut components = Path::new(key).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Some(storage_path.join(key)),
        _ => None,
    }
}

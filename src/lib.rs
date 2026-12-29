// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

mod logging;

pub use logging::{LogOutput, LoggingConfig, init_logging};
pub use spool_core;
pub use spool_core::connect_db;

use compio::{fs::DirBuilder, net::TcpListener};
use complite::DatabaseConfig;
use serde::Deserialize;
use socket2::SockRef;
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
    #[serde(default)]
    pub logging: LoggingConfig,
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
///
/// # Errors
///
/// Currently this function never returns an error because missing or unreadable
/// `.env` files are ignored.
pub fn load_env() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    Ok(())
}

/// Loads the configuration from a `spool.toml` file.
///
/// # Errors
///
/// Returns an error if `spool.toml` cannot be read, is not valid UTF-8, or
/// cannot be parsed as a valid [`Config`] TOML document.
pub async fn load_config() -> Result<Config, Box<dyn std::error::Error>> {
    load_config_from("spool.toml").await
}

/// Loads the configuration from a specific TOML file path.
///
/// # Errors
///
/// Returns an error if `path` cannot be read, is not valid UTF-8, or cannot be
/// parsed as a valid [`Config`] TOML document.
pub async fn load_config_from(
    path: impl AsRef<Path>,
) -> Result<Config, Box<dyn std::error::Error>> {
    let path = path.as_ref();
    let bytes = compio::fs::read(path)
        .await
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let config = toml::from_str(std::str::from_utf8(&bytes)?).map_err(|error| {
        format!(
            "bad config in {}\n{}",
            path.display(),
            error.to_string().trim_end()
        )
    })?;
    Ok(config)
}

/// Ensures the storage directory exists.
///
/// # Errors
///
/// Returns an error if creating `path` or any missing parent directory fails.
pub async fn setup_storage(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    DirBuilder::new().recursive(true).create(path).await?;
    Ok(())
}

/// Starts listening for connections on `address`.
///
/// Without nodelay, small downloads wait 40 ms when a connection is reused.
/// tako doesn't set it for compio, but connections get it from the listener.
///
/// # Errors
///
/// Returns an error if `address` can't be used.
pub async fn listen(address: &str) -> std::io::Result<TcpListener> {
    let listener = TcpListener::bind(address).await?;
    SockRef::from(&listener).set_tcp_nodelay(true)?;

    Ok(listener)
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

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::{listen, load_config_from};
    use tempfile::TempDir;

    #[compio::test]
    async fn small_downloads_are_not_delayed() {
        let listener = listen("127.0.0.1:0").await.expect("port should be free");
        let address = listener.local_addr().expect("address should be known");
        let _client = std::net::TcpStream::connect(address).expect("client should connect");

        let (connection, _) = listener.accept().await.expect("connection should arrive");

        assert!(connection.nodelay().expect("nodelay should be readable"));
    }

    #[compio::test]
    async fn config_errors_say_what_is_wrong_and_where() {
        let directory = TempDir::new().expect("temporary directory should be created");
        let path = directory.path().join("spool.toml");

        let error = load_config_from(&path)
            .await
            .expect_err("missing config should fail")
            .to_string();
        assert!(error.contains("cannot read"));
        assert!(error.contains("spool.toml"));

        std::fs::write(&path, "[logging]\noutput = \"ysakjsd\"\n")
            .expect("config should be written");
        let error = load_config_from(&path)
            .await
            .expect_err("bad value should fail")
            .to_string();
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("unknown variant `ysakjsd`"), "{error}");
    }
}

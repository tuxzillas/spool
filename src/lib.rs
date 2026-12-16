// reimports
pub use spool_core;

pub use spool_core::connect_db;

// imports

use compio::fs::DirBuilder;
use serde::Deserialize;
use std::path::PathBuf;

// structs

#[derive(Clone)]
pub struct SpoolState {
    pub db: spool_core::Database,
    pub config: Config,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub address: String,
    pub max_file_size_bytes: usize,
    pub storage_path: PathBuf,
}

/// Loads environment variables from a `.env` file if such exists. Uses dotenvy crate.
pub fn load_env() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    Ok(())
}

/// Loads the configuration from a `spool.toml` file.
pub async fn load_config() -> Result<Config, Box<dyn std::error::Error>> {
    let bytes = compio::fs::read("spool.toml").await?;
    Ok(toml::from_str(std::str::from_utf8(&bytes)?)?)
}

pub async fn setup_storage(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    DirBuilder::new().recursive(true).create(path).await?;
    Ok(())
}
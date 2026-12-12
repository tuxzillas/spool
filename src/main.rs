// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use tako::{CompioServer, extractors::multipart::MultipartConfig, router::Router};

use serde::Deserialize;

mod download;
mod serve;
mod types;

#[derive(Clone)]
pub struct SpoolState {
    db: spool_core::Database,
    config: Config,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub address: String,
    pub max_file_size_bytes: usize,
    pub storage_path: String,
}

// Multipart boundaries and headers are part of the HTTP body, not the file payload.
// Keep them bounded while leaving enough room for normal multipart framing.
const MULTIPART_OVERHEAD_LIMIT_BYTES: usize = 64 * 1024;

fn upload_body_limit(max_file_size_bytes: usize) -> usize {
    max_file_size_bytes.saturating_add(MULTIPART_OVERHEAD_LIMIT_BYTES)
}

async fn load_config() -> Result<Config, Box<dyn std::error::Error>> {
    let bytes = compio::fs::read("spool.toml").await?;
    let text = std::str::from_utf8(&bytes)?;
    Ok(toml::from_str(text)?)
}

#[compio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();

    tracing::info!("Starting spool server...");

    dotenvy::dotenv().ok();

    let database_url =
        std::env::var("DATABASE_URL").map_err(|error| sqlx::Error::Configuration(error.into()))?;

    let db = spool_core::connect_db(&database_url).await?;

    let state = SpoolState {
        db,
        config: load_config().await?,
    };

    let mut router = Router::new();

    let multipart_limit = upload_body_limit(state.config.max_file_size_bytes) as u64;

    let multipart_config = MultipartConfig::new()
        .total_size_limit(multipart_limit)
        .per_part_size_limit(multipart_limit)
        .max_parts(1);

    router.with_state(state.clone());
    router.with_state(multipart_config);

    router.get("/", serve::root::hello);
    router.get("/{file_hash}", serve::files::serve);
    router.post("/upload", download::files::download);

    tracing::info!("Spool listening on {}", state.config.address);

    let server = CompioServer::builder().build().try_spawn_http(
        compio::net::TcpListener::bind(&state.config.address).await?,
        router,
    );

    #[allow(clippy::expect_used)]
    server.expect("it's over dude").shutdown_on_signal().await?;
    // rustc is forcing me to add .expect and I don't know why
    // it works so whatevs!

    Ok(())
}

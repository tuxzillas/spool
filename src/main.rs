// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use tako::{CompioServer, ServerConfig, extractors::multipart::MultipartConfig, router::Router};
use tracing_subscriber::filter::{EnvFilter, LevelFilter};

use spool::{SpoolState, load_config, load_env};

mod download;
mod serve;
mod types;

// Multipart boundaries and headers are part of the HTTP body, not the file payload.
// Keep them bounded while leaving enough room for normal multipart framing.
const MULTIPART_OVERHEAD_LIMIT_BYTES: u64 = 64 * 1024;

fn upload_body_limit(max_file_size_bytes: u64) -> u64 {
    max_file_size_bytes.saturating_add(MULTIPART_OVERHEAD_LIMIT_BYTES)
}

#[compio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    tracing::info!("Starting spool server...");

    load_env()?;

    let database_url = std::env::var("DATABASE_URL")?;

    let config = load_config().await?;

    let db = spool::connect_db(&database_url, &config.database).await?;

    let state = SpoolState {
        db,
        config: config.clone(),
    };

    let mut router = Router::new();

    let multipart_limit = upload_body_limit(state.config.server.max_file_size_bytes);

    let multipart_config = MultipartConfig::new()
        .total_size_limit(multipart_limit)
        .per_part_size_limit(multipart_limit)
        .max_parts(1);

    router.with_state(state.clone());
    router.with_state(multipart_config);

    router.get("/", serve::root::hello);
    router.get("/{file_hash}", serve::files::serve);
    router.post("/upload", download::files::download);

    tracing::info!("Spool listening on {}", state.config.server.address);

    let server = CompioServer::builder()
        .config(ServerConfig {
            max_connections: Some(state.config.server.max_connections),
            ..ServerConfig::default()
        })
        .try_build()?
        .try_spawn_http(
            compio::net::TcpListener::bind(&state.config.server.address).await?,
            router,
        );

    #[allow(clippy::expect_used)]
    server.expect("it's over dude").shutdown_on_signal().await?;
    // rustc is forcing me to add .expect and I don't know why
    // it works so whatevs!

    Ok(())
}

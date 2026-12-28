// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use std::process::ExitCode;
use tako::{CompioServer, ServerConfig, extractors::multipart::MultipartConfig, router::Router};

use spool::{SpoolState, init_logging, load_config, load_env};

mod download;
mod error;
mod serve;

// Multipart boundaries and headers are part of the HTTP body, not the file payload.
// Keep them bounded while leaving enough room for normal multipart framing.
const MULTIPART_OVERHEAD_LIMIT_BYTES: u64 = 64 * 1024;

fn upload_body_limit(max_file_size_bytes: u64) -> u64 {
    max_file_size_bytes.saturating_add(MULTIPART_OVERHEAD_LIMIT_BYTES)
}

// returning the error from main would print its Debug output
#[allow(clippy::print_stderr)]
#[compio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    load_env()?;

    let config = load_config().await?;

    init_logging(&config.logging)?;

    tracing::info!("Starting spool server...");

    let database_url = std::env::var("DATABASE_URL")
        .map_err(|error| format!("cannot read DATABASE_URL: {error}"))?;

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

    let address = &state.config.server.address;
    let listener = compio::net::TcpListener::bind(address)
        .await
        .map_err(|error| format!("cannot listen on {address}: {error}"))?;

    tracing::info!("Spool listening on {address}");

    let server = CompioServer::builder()
        .config(ServerConfig {
            max_connections: Some(state.config.server.max_connections),
            ..ServerConfig::default()
        })
        .try_build()?
        .try_spawn_http(listener, router);

    #[allow(clippy::expect_used)]
    server.expect("it's over dude").shutdown_on_signal().await?;
    // rustc is forcing me to add .expect and I don't know why
    // it works so whatevs!

    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[allow(clippy::expect_used)]
mod tests {
    use compio::{
        driver::{DriverType, ProactorBuilder},
        runtime::RuntimeBuilder,
    };

    // docker blocks io_uring, so spool can't start there without the fallback
    #[test]
    fn can_run_without_io_uring() {
        let mut proactor = ProactorBuilder::new();
        proactor.driver_type(DriverType::Poll);

        let runtime = RuntimeBuilder::new()
            .with_proactor(proactor)
            .build()
            .expect("create runtime");

        assert_eq!(runtime.driver_type(), DriverType::Poll);
    }
}

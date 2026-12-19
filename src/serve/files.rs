// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use std::path::PathBuf;
use tako::{
    StatusCode,
    extractors::{path::Path, state::State},
    file_stream::FileStream,
    responder::Responder,
};

use crate::{SpoolState, types::ErrorStatus};

pub async fn serve(
    State(state): State<SpoolState>,
    Path(file_hash): Path<String>,
) -> Result<impl Responder, ErrorStatus> {
    tracing::debug!("Request handler reached");
    if file_hash.len() != 64 || !file_hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err((StatusCode::BAD_REQUEST, "Invalid hash").into());
    }
    tracing::debug!(hash = %file_hash, "Looking up file metadata");
    let Some(mimetype) = state.db.get_file_metadata(&file_hash).await? else {
        return Err((StatusCode::NOT_FOUND, "File not found").into());
    };
    tracing::debug!(?mimetype, "Metadata lookup completed");
    let mut resp =
        FileStream::from_path(PathBuf::from(&state.config.server.storage_path).join(&file_hash))
            .await?;
    resp.content_type = Some(mimetype);
    resp.file_name = None;

    Ok(resp)
}

/* #[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::serve;
    use crate::{Config, SpoolState};
    use axum::{
        body::to_bytes,
        extract::{Path, State},
        http::{StatusCode, header},
        response::IntoResponse,
    };
    use spool_core::Database;
    use sqlx::sqlite::SqlitePoolOptions;
    use tempfile::TempDir;

    #[tokio::test]
    async fn serves_untrusted_html_as_attachment_with_security_headers() {
        let storage = TempDir::new().expect("storage directory should be created");
        let hash = "a".repeat(64);
        tokio::fs::write(storage.path().join(&hash), "<script>alert(1)</script>")
            .await
            .expect("fixture file should be written");
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database should connect");
        sqlx::migrate!("crates/spool-sqlite/migrations")
            .run(&db)
            .await
            .expect("migrations should succeed");
        let db = Database::Sqlite(db);
        db.insert_file(&hash, "text/html", 26)
            .await
            .expect("HTML metadata should be inserted");

        let response = serve(
            State(SpoolState {
                db,
                config: Config {
                    address: "http://localhost".to_owned(),
                    max_file_size_bytes: 1024,
                    storage_path: storage.path().to_string_lossy().into_owned(),
                },
            }),
            Path(hash.clone()),
        )
        .await
        .expect("known file should be served")
        .into_response();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "attachment"
        );
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("response body should read"),
            "<script>alert(1)</script>"
        );
    }
}
*/

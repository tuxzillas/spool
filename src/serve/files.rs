// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use http::{HeaderValue, header};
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

    // make browsers download uploads instead of opening them
    let mut resp = resp.into_response();
    resp.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment"),
    );

    Ok(resp)
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::serve;
    use crate::SpoolState;
    use complite::DatabaseConfig;
    use http::header;
    use spool::{Config, ServerConfig, connect_db};
    use tako::{
        StatusCode,
        extractors::{path::Path, state::State},
        responder::Responder,
    };
    use tempfile::TempDir;

    #[compio::test]
    async fn serves_untrusted_html_as_attachment_with_security_headers() {
        let storage = TempDir::new().expect("storage directory should be created");
        let hash = "a".repeat(64);
        std::fs::write(storage.path().join(&hash), "<script>alert(1)</script>")
            .expect("fixture file should be written");
        let db = connect_db("sqlite://:memory:", &DatabaseConfig::default())
            .await
            .expect("in-memory database should connect");
        db.insert_file(&hash, "text/html", 25)
            .await
            .expect("HTML metadata should be inserted");

        let state = SpoolState {
            db,
            config: Config {
                server: ServerConfig {
                    address: "http://localhost".to_owned(),
                    max_file_size_bytes: 1024,
                    storage_path: storage.path().to_path_buf(),
                    max_connections: 1,
                },
                database: DatabaseConfig::default(),
            },
        };
        let response = serve(State(state.into()), Path(hash))
            .await
            .expect("known file should be served")
            .into_response();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert_eq!(
            response.headers()[header::CONTENT_DISPOSITION],
            "attachment"
        );
    }
}

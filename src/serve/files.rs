// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use http::{HeaderValue, header};
use std::path::PathBuf;
use tako::{
    StatusCode,
    extractors::{
        header_map::HeaderMap,
        path::Path,
        range::{Range, RangeSpec},
        state::State,
    },
    file_stream::{FileStream, evaluate_conditional},
    responder::Responder,
};

use crate::{SpoolState, types::ErrorStatus};

/// The range to send, or `None` to send the whole file.
fn requested_range(headers: &http::HeaderMap, etag: &str) -> Option<RangeSpec> {
    // the client has an older file, so start over
    if headers
        .get(header::IF_RANGE)
        .is_some_and(|value| value != etag)
    {
        return None;
    }

    let range = Range::from_headers(headers).ok()??;
    // only single ranges are supported
    (range.specs.len() == 1).then(|| range.single())?
}

pub async fn serve(
    State(state): State<SpoolState>,
    Path(file_hash): Path<String>,
    HeaderMap(headers): HeaderMap,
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

    // files are named by their hash, so it never changes for the same content
    let etag = format!("\"{file_hash}\"");
    if let Some(resp) = evaluate_conditional(&headers, Some(&etag), None) {
        return Ok(resp);
    }

    let path = PathBuf::from(&state.config.server.storage_path).join(&file_hash);
    let mut file = FileStream::from_path(&path).await?;
    let size = file.content_size.unwrap_or_default();

    let mut resp = if let Some(range) = requested_range(&headers, &etag) {
        // an end past the file size gives a 416
        let (start, end) = range.resolve(size).unwrap_or((size, size));
        FileStream::try_range_response(&path, start, end).await?
    } else {
        file.file_name = None;
        file.into_response()
    };

    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::try_from(mimetype).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
    );
    resp.headers_mut().insert(
        header::ETAG,
        HeaderValue::try_from(etag).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
    );
    resp.headers_mut()
        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));

    // make browsers download uploads instead of opening them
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
    use http_body::Body;
    use spool::{Config, LoggingConfig, ServerConfig, connect_db};
    use std::{future::poll_fn, pin::Pin};
    use tako::{
        StatusCode,
        extractors::{header_map::HeaderMap, path::Path, state::State},
        responder::Responder,
        types::Response,
    };
    use tempfile::TempDir;

    const HTML: &str = "<script>alert(1)</script>";

    async fn get(headers: &[(header::HeaderName, &str)]) -> Response {
        let storage = TempDir::new().expect("storage directory should be created");
        let hash = "a".repeat(64);
        std::fs::write(storage.path().join(&hash), HTML).expect("fixture file should be written");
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
                logging: LoggingConfig::default(),
            },
        };
        let headers = headers
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    value.parse().expect("header value should parse"),
                )
            })
            .collect();
        serve(State(state.into()), Path(hash), HeaderMap(headers))
            .await
            .expect("known file should be served")
            .into_response()
    }

    async fn body(response: Response) -> String {
        let mut body = response.into_body();
        let mut out = Vec::new();
        while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            out.extend(
                frame
                    .expect("body should be readable")
                    .into_data()
                    .expect("body should only contain data"),
            );
        }
        String::from_utf8(out).expect("body should be text")
    }

    #[compio::test]
    async fn serves_untrusted_html_as_attachment_with_security_headers() {
        for headers in [&[][..], &[(header::RANGE, "bytes=0-7")]] {
            let response = get(headers).await;
            assert!(response.status().is_success());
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

    #[compio::test]
    async fn resumes_downloads() {
        for (range, content_range, expected) in [
            ("bytes=8-", "bytes 8-24/25", &HTML[8..]),
            ("bytes=0-7", "bytes 0-7/25", &HTML[..8]),
            ("bytes=-9", "bytes 16-24/25", &HTML[16..]),
        ] {
            let response = get(&[(header::RANGE, range)]).await;
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(response.headers()[header::CONTENT_RANGE], content_range);
            assert_eq!(body(response).await, expected);
        }

        let response = get(&[(header::RANGE, "bytes=25-")]).await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[compio::test]
    async fn sends_the_whole_file_when_a_range_cannot_be_used() {
        for headers in [
            &[(header::RANGE, "nonsense")][..],
            &[(header::RANGE, "bytes=0-1,4-5")],
            &[(header::RANGE, "bytes=8-"), (header::IF_RANGE, "\"old\"")],
        ] {
            let response = get(headers).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(body(response).await, HTML);
        }
    }

    #[compio::test]
    async fn skips_files_the_client_already_has() {
        let etag = format!("\"{}\"", "a".repeat(64));
        let response = get(&[(header::IF_NONE_MATCH, &etag)]).await;
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(body(response).await, "");
    }
}

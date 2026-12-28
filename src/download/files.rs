// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use compio::time::timeout;
use send_wrapper::SendWrapper;
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path, time::Duration};
use tako::{
    StatusCode,
    extractors::{FromRequest, json::Json, multipart::TakoMultipart, state::State},
    types::Request,
};

use crate::SpoolState;
use crate::types::ErrorStatus;

use super::preamble::limit_preamble;

const UPLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Fails if the client stops sending for too long.
async fn read_or_timeout<T>(read: impl Future<Output = T>) -> Result<T, ErrorStatus> {
    // compio timers aren't Send but handlers have to be
    SendWrapper::new(timeout(UPLOAD_IDLE_TIMEOUT, read))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "upload timed out").into())
}

// duckie why in the NAME of our holy lord did you not rewrite the tests

pub async fn download(mut req: Request) -> Result<(StatusCode, Json<String>), ErrorStatus> {
    let State(state) = State::<SpoolState>::from_request(&mut req)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "missing server state"))?;

    limit_preamble(&mut req);

    let TakoMultipart(mut multipart) = TakoMultipart::from_request(&mut req)
        .await
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid multipart body"))?;

    let Some(mut field) = read_or_timeout(multipart.next_field())
        .await?
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid multipart body"))?
    else {
        return Err((StatusCode::BAD_REQUEST, "missing file field").into());
    };

    if field.name() != Some("file") {
        return Err((
            StatusCode::BAD_REQUEST,
            "please include a file header",
            "request did not include a file header",
        )
            .into());
    }

    let max_bytes = state.config.server.max_file_size_bytes;
    let mut fsize_bytes = 0u64;
    let mut hasher = Sha256::new();

    // this will be replaced with a hand rolled tempfile (some day)

    let mut file = tempfile::Builder::new()
        .prefix(".temp-spool-")
        .tempfile_in(&state.config.server.storage_path)?;

    let mut sniffed: Option<String> = None;

    let content_type = field
        .content_type()
        .filter(|ctype| ctype.to_string() != "application/octet-stream")
        .map(ToString::to_string);
    let filename = field.file_name().map(str::to_owned);

    while let Some(chunk) = read_or_timeout(field.chunk())
        .await?
        .map_err(|_| (StatusCode::BAD_REQUEST, "failed to read field chunks"))?
    {
        fsize_bytes = fsize_bytes
            .checked_add(chunk.len() as u64)
            .ok_or((StatusCode::PAYLOAD_TOO_LARGE, "file too large"))?;

        if fsize_bytes > max_bytes {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "file too large").into());
        }

        if sniffed.is_none() {
            sniffed = infer::get(&chunk).map(|kind| kind.mime_type().to_owned());
        }

        hasher.update(&chunk);
        file.write_all(&chunk)?;
    }

    let mimetype = sniffed
        .or(content_type)
        .or_else(|| {
            filename
                .as_deref()
                .and_then(|name| mime_guess::from_path(name).first_raw())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "application/octet-stream".to_owned());

    let hash_hex = hex::encode(hasher.finalize());

    match file.persist_noclobber(Path::new(&state.config.server.storage_path).join(&hash_hex)) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            drop(error.file);
        }
        Err(error) => return Err(error.into()),
    }

    let db_size = i64::try_from(fsize_bytes)
        .map_err(|_| (StatusCode::PAYLOAD_TOO_LARGE, "file too large"))?;

    state.db.insert_file(&hash_hex, &mimetype, db_size).await?;

    Ok((
        StatusCode::CREATED,
        Json(format!("{}/{}", state.config.server.address, hash_hex)),
    ))
}

/*#[allow(clippy::cast_possible_wrap)]
#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::download;
    use crate::{Config, SpoolState};
    use axum::{
        Json,
        body::Body,
        extract::{FromRequest, Multipart, State},
        http::{Request, StatusCode},
        response::IntoResponse,
    };
    use sha2::Digest;
    use spool_core::Database;
    use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
    use tempfile::TempDir;

    fn sqlite_pool(database: &Database) -> Option<&SqlitePool> {
        match database {
            Database::Sqlite(pool) => Some(pool),
            Database::Postgres(_) => None,
        }
    }

    async fn test_state(storage: &TempDir, max_file_size_bytes: usize) -> SpoolState {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database should connect");
        sqlx::migrate!("crates/spool-sqlite/migrations")
            .run(&db)
            .await
            .expect("migrations should succeed");
        SpoolState {
            db: Database::Sqlite(db),
            config: Config {
                address: "http://localhost".to_owned(),
                max_file_size_bytes,
                storage_path: storage.path().to_string_lossy().into_owned(),
            },
        }
    }

    async fn multipart(body: &str) -> Multipart {
        let request = Request::builder()
            .header("content-type", "multipart/form-data; boundary=boundary")
            .body(Body::from(body.to_owned()))
            .expect("request should build");
        Multipart::from_request(request, &())
            .await
            .expect("multipart request should parse")
    }

    fn file_part(name: &str, headers: &str, content: &str) -> String {
        format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"{name}\"{headers}\r\n\r\n{content}\r\n--boundary--\r\n"
        )
    }

    #[tokio::test]
    async fn stores_file_with_content_hash_size_and_detected_mime_type() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 1024).await;
        let data = b"hello upload";
        let body = format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"note.txt\"\r\nContent-Type: text/plain\r\n\r\n{}\r\n--boundary--\r\n",
            String::from_utf8_lossy(data)
        );

        let (status, Json(url)) = download(State(state.clone()), multipart(&body).await)
            .await
            .expect("upload should succeed");
        let hash = hex::encode(sha2::Sha256::digest(data));
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(url, format!("http://localhost/{hash}"));
        assert_eq!(
            std::fs::read(storage.path().join(&hash)).expect("file should exist"),
            data
        );
        let row: (String, i64) =
            sqlx::query_as("SELECT mimetype, file_size_bytes FROM files WHERE hash_filename = ?")
                .bind(&hash)
                .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
                .await
                .expect("metadata should be inserted");
        assert_eq!(row, ("text/plain".to_owned(), data.len() as i64));
    }

    #[tokio::test]
    async fn repeated_upload_returns_created_and_preserves_blob_metadata() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 1024).await;
        let data = b"repeat upload";
        let body = format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"first.txt\"\r\nContent-Type: text/plain\r\n\r\n{}\r\n--boundary--\r\n",
            String::from_utf8_lossy(data)
        );

        for _ in 0..2 {
            let (status, Json(url)) = download(State(state.clone()), multipart(&body).await)
                .await
                .expect("identical upload should succeed");
            let hash = hex::encode(sha2::Sha256::digest(data));
            assert_eq!(status, StatusCode::CREATED);
            assert_eq!(url, format!("http://localhost/{hash}"));
        }

        let hash = hex::encode(sha2::Sha256::digest(data));
        assert_eq!(
            std::fs::read(storage.path().join(&hash)).expect("blob should exist"),
            data
        );
        assert_eq!(
            std::fs::read_dir(storage.path())
                .expect("storage should exist")
                .count(),
            1
        );
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE hash_filename = ?")
            .bind(&hash)
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(rows, 1);
        let row: (String, i64) =
            sqlx::query_as("SELECT mimetype, file_size_bytes FROM files WHERE hash_filename = ?")
                .bind(&hash)
                .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
                .await
                .expect("metadata should exist");
        assert_eq!(row, ("text/plain".to_owned(), data.len() as i64));
    }

    #[tokio::test]
    async fn accepts_existing_destination_that_does_not_match_its_hash() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 1024).await;
        let data = b"occupied destination";
        let hash = hex::encode(sha2::Sha256::digest(data));
        std::fs::create_dir(storage.path().join(&hash)).expect("destination should be occupied");
        let body = file_part("file", "", "occupied destination");

        let (status, Json(url)) = download(State(state.clone()), multipart(&body).await)
            .await
            .expect("occupied destination should be treated as an existing upload");
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(url, format!("http://localhost/{hash}"));
        assert!(storage.path().join(&hash).is_dir());
        assert_eq!(
            std::fs::read_dir(storage.path())
                .expect("storage should exist")
                .count(),
            1
        );
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(rows, 1);
    }

    #[tokio::test]
    async fn rejects_upload_when_storage_path_is_not_a_directory() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let storage_path = storage.path().join("storage-file");
        std::fs::write(&storage_path, b"not a directory")
            .expect("storage path placeholder should be created");
        let mut state = test_state(&storage, 1024).await;
        state.config.storage_path = storage_path.to_string_lossy().into_owned();
        let body = file_part("file", "", "upload");

        let response = download(State(state.clone()), multipart(&body).await)
            .await
            .expect_err("unusable storage path should fail")
            .into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn accepts_empty_file_and_records_zero_bytes() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 0).await;
        let body = file_part("file", "; filename=\"empty.bin\"", "");
        let result = download(State(state.clone()), multipart(&body).await).await;
        assert!(result.is_ok(), "empty files are within a zero-byte limit");
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files WHERE file_size_bytes = 0")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn accepts_file_exactly_at_configured_limit() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 4).await;
        let body = file_part("file", "", "four");

        let (status, Json(url)) = download(State(state.clone()), multipart(&body).await)
            .await
            .expect("file at the configured payload limit should succeed");
        assert_eq!(status, StatusCode::CREATED);
        let hash = hex::encode(sha2::Sha256::digest(b"four"));
        assert_eq!(url, format!("http://localhost/{hash}"));
        assert_eq!(
            std::fs::read(storage.path().join(&hash)).expect("blob should exist"),
            b"four"
        );
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(rows, 1);
    }

    #[tokio::test]
    async fn rejects_file_larger_than_limit_without_persisting_it() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 3).await;
        let body = file_part("file", "", "four");
        let response = download(State(state.clone()), multipart(&body).await)
            .await
            .expect_err("oversized upload should fail")
            .into_response();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(
            std::fs::read_dir(storage.path())
                .expect("storage should exist")
                .count(),
            0
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn rejects_first_field_that_is_not_named_file() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 100).await;
        let body = file_part("other", "", "data");
        let response = download(State(state.clone()), multipart(&body).await)
            .await
            .expect_err("wrong field should fail")
            .into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            std::fs::read_dir(storage.path())
                .expect("storage should exist")
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn rejects_multipart_body_without_file_field() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let state = test_state(&storage, 100).await;
        let response = download(State(state.clone()), multipart("--boundary--\r\n").await)
            .await
            .expect_err("missing file field should fail")
            .into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM files")
            .fetch_one(sqlite_pool(&state.db).expect("test database should be SQLite"))
            .await
            .expect("metadata query should succeed");
        assert_eq!(count, 0);
        assert_eq!(
            std::fs::read_dir(storage.path())
                .expect("storage should exist")
                .count(),
            0
        );
    }
}
*/

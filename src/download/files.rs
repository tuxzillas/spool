// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use bytes::Bytes;
use compio::time::timeout;
use http_body::Body;
use send_wrapper::SendWrapper;
use sha2::{Digest, Sha256};
use std::{future::poll_fn, io::Write, path::Path, pin::Pin, time::Duration};
use tako::{
    StatusCode,
    extractors::{FromRequest, json::Json, multipart::TakoMultipart, state::State},
    types::Request,
};

use crate::error::Error;
use crate::{SpoolState, upload_body_limit};

use super::preamble::limit_preamble;

const UPLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Fails if the client stops sending for too long.
async fn read_or_timeout<T>(read: impl Future<Output = T>) -> Result<T, Error> {
    // compio timers aren't Send but handlers have to be
    SendWrapper::new(timeout(UPLOAD_IDLE_TIMEOUT, read))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "upload timed out").into())
}

/// Reads the rest of the upload without keeping it.
/// Browsers show an error if they get an answer while they're still sending.
async fn skip_rest(req: &mut Request, mut allowed: u64) -> Result<(), Error> {
    while let Some(frame) =
        read_or_timeout(poll_fn(|cx| Pin::new(req.body_mut()).poll_frame(cx))).await?
    {
        let frame = frame.map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                "failed to read the rest of the upload",
            )
        })?;

        allowed = allowed
            .checked_sub(frame.data_ref().map_or(0, Bytes::len) as u64)
            .ok_or((StatusCode::PAYLOAD_TOO_LARGE, "upload too large"))?;
    }

    Ok(())
}

// duckie why in the NAME of our holy lord did you not rewrite the tests

pub async fn download(mut req: Request) -> Result<(StatusCode, Json<String>), Error> {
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
    drop(field);
    drop(multipart);

    skip_rest(&mut req, upload_body_limit(max_bytes) - fsize_bytes).await?;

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

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::download;
    use crate::SpoolState;
    use bytes::Bytes;
    use complite::DatabaseConfig;
    use http::header;
    use http_body::{Body, Frame};
    use sha2::{Digest, Sha256};
    use spool::{Config, LoggingConfig, ServerConfig, connect_db, upload_body_limit};
    use spool_core::Database;
    use std::{
        future::poll_fn,
        io,
        path::PathBuf,
        pin::Pin,
        task::{Context, Poll},
        vec,
    };
    use tako::{
        StatusCode, body::TakoBody, extractors::multipart::MultipartConfig, router::Router,
        types::Response,
    };
    use tempfile::TempDir;

    struct TestServer {
        storage: TempDir,
        db: Database,
        router: Router,
    }

    impl TestServer {
        async fn new(max_file_size_bytes: u64) -> Self {
            let storage = TempDir::new().expect("temporary storage should be created");
            let path = storage.path().to_path_buf();
            Self::with_storage_path(storage, path, max_file_size_bytes).await
        }

        async fn with_storage_path(
            storage: TempDir,
            storage_path: PathBuf,
            max_file_size_bytes: u64,
        ) -> Self {
            let db = connect_db("sqlite://:memory:", &DatabaseConfig::default())
                .await
                .expect("in-memory database should connect");
            let limit = upload_body_limit(max_file_size_bytes);

            // same setup as main
            let mut router = Router::new();
            router.with_state(SpoolState {
                db: db.clone(),
                config: Config {
                    server: ServerConfig {
                        address: "http://localhost".to_owned(),
                        max_file_size_bytes,
                        storage_path,
                        max_connections: 1,
                    },
                    database: DatabaseConfig::default(),
                    logging: LoggingConfig::default(),
                },
            });
            router.with_state(
                MultipartConfig::new()
                    .total_size_limit(limit)
                    .per_part_size_limit(limit)
                    .max_parts(1),
            );
            router.post("/upload", download);

            Self {
                storage,
                db,
                router,
            }
        }

        async fn upload(&self, body: impl Into<Vec<u8>>) -> (StatusCode, String) {
            self.send(TakoBody::from(body.into())).await
        }

        async fn send(&self, body: TakoBody) -> (StatusCode, String) {
            let request = http::Request::builder()
                .method("POST")
                .uri("/upload")
                .header(
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=boundary",
                )
                .body(body)
                .expect("request should build");
            let response = self.router.dispatch(request).await;
            (response.status(), read_body(response).await)
        }

        fn stored_files(&self) -> usize {
            std::fs::read_dir(self.storage.path())
                .expect("storage should exist")
                .count()
        }

        fn read(&self, hash: &str) -> Vec<u8> {
            std::fs::read(self.storage.path().join(hash)).expect("file should exist")
        }

        async fn rows(&self) -> Vec<(String, String, i64)> {
            let Database::Sqlite(db) = &self.db;
            db.query_map(
                "SELECT hash_filename, mimetype, file_size_bytes FROM files",
                (),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .await
            .expect("metadata query should succeed")
        }

        async fn assert_nothing_stored(&self) {
            assert_eq!(self.stored_files(), 0);
            assert_eq!(self.rows().await, []);
        }
    }

    /// Arrives one chunk at a time, like a real upload.
    struct Chunks {
        chunks: vec::IntoIter<io::Result<Bytes>>,
        ready: bool,
    }

    impl Body for Chunks {
        type Data = Bytes;
        type Error = io::Error;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
            self.ready = !self.ready;
            if self.ready {
                Poll::Ready(self.chunks.next().map(|chunk| chunk.map(Frame::data)))
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    async fn read_body(response: Response) -> String {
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

    fn hash(data: &[u8]) -> String {
        hex::encode(Sha256::digest(data))
    }

    fn url(data: &[u8]) -> String {
        format!("\"http://localhost/{}\"", hash(data))
    }

    fn file_part(name: &str, headers: &str, content: &[u8]) -> Vec<u8> {
        let mut body = format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"{name}\"{headers}\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n--boundary--\r\n");
        body
    }

    #[compio::test]
    async fn stores_file_with_content_hash_size_and_detected_mime_type() {
        let server = TestServer::new(1024).await;
        let data = b"hello upload";

        let (status, body) = server
            .upload(file_part(
                "file",
                "; filename=\"note.txt\"\r\nContent-Type: text/plain",
                data,
            ))
            .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body, url(data));
        assert_eq!(server.read(&hash(data)), data);
        assert_eq!(
            server.rows().await,
            [(hash(data), "text/plain".to_owned(), 12)]
        );
    }

    #[compio::test]
    async fn repeated_upload_returns_created_and_preserves_blob_metadata() {
        let server = TestServer::new(1024).await;
        let data = b"repeat upload";

        // the second type is different, but the first one is kept
        for content_type in ["text/plain", "text/html"] {
            let headers = format!("\r\nContent-Type: {content_type}");
            let (status, body) = server.upload(file_part("file", &headers, data)).await;
            assert_eq!(status, StatusCode::CREATED);
            assert_eq!(body, url(data));
        }

        assert_eq!(server.read(&hash(data)), data);
        assert_eq!(server.stored_files(), 1);
        assert_eq!(
            server.rows().await,
            [(hash(data), "text/plain".to_owned(), 13)]
        );
    }

    #[compio::test]
    async fn accepts_existing_destination_that_does_not_match_its_hash() {
        let server = TestServer::new(1024).await;
        let data = b"occupied destination";
        let destination = server.storage.path().join(hash(data));
        std::fs::create_dir(&destination).expect("destination should be occupied");

        let (status, body) = server.upload(file_part("file", "", data)).await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body, url(data));
        assert!(destination.is_dir());
        assert_eq!(server.stored_files(), 1);
        assert_eq!(server.rows().await.len(), 1);
    }

    #[compio::test]
    async fn rejects_upload_when_storage_path_is_not_a_directory() {
        let storage = TempDir::new().expect("temporary storage should be created");
        let path = storage.path().join("storage-file");
        std::fs::write(&path, b"not a directory")
            .expect("storage path placeholder should be created");
        let server = TestServer::with_storage_path(storage, path, 1024).await;

        let (status, body) = server.upload(file_part("file", "", b"upload")).await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        // the real error only goes to the logs
        assert_eq!(body, "internal server error");
        assert_eq!(server.rows().await, []);
    }

    #[compio::test]
    async fn accepts_empty_file_and_records_zero_bytes() {
        let server = TestServer::new(0).await;

        let (status, _) = server
            .upload(file_part("file", "; filename=\"empty.bin\"", b""))
            .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(server.read(&hash(b"")), b"");
        assert_eq!(server.rows().await[0].2, 0);
    }

    #[compio::test]
    async fn accepts_file_exactly_at_configured_limit() {
        let server = TestServer::new(4).await;

        let (status, body) = server.upload(file_part("file", "", b"four")).await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body, url(b"four"));
        assert_eq!(server.read(&hash(b"four")), b"four");
        assert_eq!(server.rows().await.len(), 1);
    }

    #[compio::test]
    async fn rejects_file_larger_than_limit_without_persisting_it() {
        for size in [4, 4096] {
            let server = TestServer::new(3).await;
            let (status, _) = server
                .upload(file_part("file", "", &vec![b'x'; size]))
                .await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{size} bytes");
            server.assert_nothing_stored().await;
        }
    }

    #[compio::test]
    async fn rejects_first_field_that_is_not_named_file() {
        let server = TestServer::new(100).await;
        let (status, _) = server.upload(file_part("other", "", b"data")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        server.assert_nothing_stored().await;
    }

    #[compio::test]
    async fn rejects_multipart_body_without_file_field() {
        let server = TestServer::new(100).await;
        let (status, _) = server.upload("--boundary--\r\n").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        server.assert_nothing_stored().await;
    }

    #[compio::test]
    async fn rejects_upload_that_is_cut_short() {
        let server = TestServer::new(1024).await;
        let mut body = file_part("file", "", b"partial data");
        body.truncate(body.len() - "\r\n--boundary--\r\n".len());

        let (status, _) = server.upload(body).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        server.assert_nothing_stored().await;
    }

    #[compio::test]
    async fn malformed_multipart_cases_do_not_persist_partial_uploads() {
        let cases = [
            b"--boundary\r\n\r\nbody\r\n--boundary--\r\n".to_vec(),
            b"--boundary\r\nContent-Disposition: invalid\r\n\r\nbody\r\n--boundary--\r\n".to_vec(),
            b"--boundary\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\nbody\r\n--wrong--\r\n".to_vec(),
        ];

        for (index, body) in cases.into_iter().enumerate() {
            let server = TestServer::new(1024).await;
            let (status, _) = server.upload(body).await;
            assert!(
                !status.is_success(),
                "malformed body {index} unexpectedly passed"
            );
            server.assert_nothing_stored().await;
        }
    }

    #[compio::test]
    async fn reads_and_ignores_everything_after_the_file() {
        let file = "--boundary\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\nfirst\r\n--boundary\r\n";
        let second_file =
            "Content-Disposition: form-data; name=\"file\"\r\n\r\nsecond\r\n--boundary--\r\n";
        let text_field =
            "Content-Disposition: form-data; name=\"note\"\r\n\r\nhi\r\n--boundary--\r\n";
        let junk = || Ok(Bytes::from(vec![b'x'; 1024]));
        let cut_off = || Err(io::ErrorKind::UnexpectedEof.into());

        for (rest, expected) in [
            (vec![Ok(second_file.into())], StatusCode::CREATED),
            (vec![Ok(text_field.into())], StatusCode::CREATED),
            (vec![junk(), junk()], StatusCode::CREATED),
            (vec![junk(), cut_off()], StatusCode::BAD_REQUEST),
            (
                (0..70).map(|_| junk()).collect(),
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
        ] {
            let server = TestServer::new(1024).await;
            let mut chunks = vec![Ok(file.into())];
            chunks.extend(rest);

            let (status, body) = server
                .send(TakoBody::new(Chunks {
                    chunks: chunks.into_iter(),
                    ready: false,
                }))
                .await;

            assert_eq!(status, expected, "{body}");
            if status == StatusCode::CREATED {
                assert_eq!(body, url(b"first"));
                assert_eq!(server.read(&hash(b"first")), b"first");
                assert_eq!(server.rows().await.len(), 1);
            } else {
                server.assert_nothing_stored().await;
            }
        }
    }

    #[compio::test]
    async fn picks_mime_type_from_contents_then_header_then_filename() {
        let png = b"\x89PNG\r\n\x1a\n rest of the image";
        for (headers, data, expected) in [
            (
                "; filename=\"a.txt\"\r\nContent-Type: text/plain",
                &png[..],
                "image/png",
            ),
            (
                "; filename=\"a.txt\"\r\nContent-Type: text/html",
                b"text",
                "text/html",
            ),
            (
                "; filename=\"a.txt\"\r\nContent-Type: application/octet-stream",
                b"text",
                "text/plain",
            ),
            ("", b"text", "application/octet-stream"),
        ] {
            let server = TestServer::new(1024).await;
            let (status, _) = server.upload(file_part("file", headers, data)).await;
            assert_eq!(status, StatusCode::CREATED);
            assert_eq!(server.rows().await[0].1, expected);
        }
    }
}

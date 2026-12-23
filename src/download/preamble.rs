// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use bytes::Bytes;
use http::header;
use http_body::{Body, Frame};
use std::{
    pin::Pin,
    task::{Context, Poll, ready},
};
use tako::{
    body::TakoBody,
    types::{BoxError, Request},
};

const PREAMBLE_LIMIT_BYTES: usize = 16 * 1024;

/// Rejects uploads that send too much before the file starts.
/// The multipart parser keeps all of that in memory.
struct PreambleLimit {
    body: TakoBody,
    boundary: Vec<u8>,
    seen: Vec<u8>,
    started: bool,
}

impl Body for PreambleLimit {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let this = self.get_mut();
        let frame = ready!(Pin::new(&mut this.body).poll_frame(cx));

        if !this.started
            && let Some(Ok(frame)) = &frame
            && let Some(data) = frame.data_ref()
        {
            let room = PREAMBLE_LIMIT_BYTES - this.seen.len();
            this.seen.extend_from_slice(&data[..data.len().min(room)]);
            this.started = file_started(&this.seen, &this.boundary);

            if this.started {
                this.seen = Vec::new();
            } else if this.seen.len() == PREAMBLE_LIMIT_BYTES {
                return Poll::Ready(Some(Err("too much data before the file".into())));
            }
        }

        Poll::Ready(frame)
    }
}

/// True once the first boundary and the part headers after it have arrived.
fn file_started(data: &[u8], boundary: &[u8]) -> bool {
    after(data, boundary)
        .and_then(|rest| after(rest, b"\r\n"))
        .and_then(|headers| after(headers, b"\r\n\r\n"))
        .is_some()
}

fn after<'a>(data: &'a [u8], pattern: &[u8]) -> Option<&'a [u8]> {
    data.windows(pattern.len())
        .position(|window| window == pattern)
        .map(|index| &data[index + pattern.len()..])
}

pub fn limit_preamble(req: &mut Request) {
    // a missing or bad boundary is rejected by the multipart extractor
    let Some(boundary) = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| multer::parse_boundary(value).ok())
    else {
        return;
    };

    let body = std::mem::take(req.body_mut());
    *req.body_mut() = TakoBody::new(PreambleLimit {
        body,
        boundary: format!("--{boundary}").into_bytes(),
        seen: Vec::new(),
        started: false,
    });
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::{PREAMBLE_LIMIT_BYTES, file_started, limit_preamble};
    use http::header;
    use tako::{
        body::TakoBody,
        extractors::{FromRequest, multipart::TakoMultipart},
        types::Request,
    };

    async fn first_field(body: Vec<u8>) -> Result<Vec<u8>, String> {
        let mut req = Request::new(TakoBody::from(body));
        req.headers_mut().insert(
            header::CONTENT_TYPE,
            "multipart/form-data; boundary=b"
                .parse()
                .expect("header should parse"),
        );
        limit_preamble(&mut req);
        let TakoMultipart(mut multipart) = TakoMultipart::from_request(&mut req)
            .await
            .expect("boundary should be found");
        multipart
            .next_field()
            .await
            .map_err(|error| format!("{error:?}"))?
            .expect("a field should exist")
            .bytes()
            .await
            .map(Vec::from)
            .map_err(|error| error.to_string())
    }

    fn upload(preamble: usize, headers: &str, file: usize) -> Vec<u8> {
        let mut body = vec![b'x'; preamble];
        body.extend_from_slice(b"\r\n--b\r\nContent-Disposition: form-data; name=\"file\"\r\n");
        body.extend_from_slice(headers.as_bytes());
        body.extend_from_slice(b"\r\n");
        body.extend(std::iter::repeat_n(b'f', file));
        body.extend_from_slice(b"\r\n--b--\r\n");
        body
    }

    #[test]
    fn needs_a_boundary_followed_by_complete_headers() {
        assert!(!file_started(b"junk\r\n\r\njunk", b"--b"));
        assert!(!file_started(b"--b\r\n\r\njunk", b"--b"));
        assert!(!file_started(b"--b\r\nA: b\r\n", b"--b"));
        assert!(file_started(b"--b\r\nA: b\r\n\r\n", b"--b"));
    }

    #[compio::test]
    async fn accepts_files_bigger_than_the_preamble_limit() {
        let file = first_field(upload(0, "", PREAMBLE_LIMIT_BYTES * 4))
            .await
            .expect("normal upload should pass");
        assert_eq!(file.len(), PREAMBLE_LIMIT_BYTES * 4);
    }

    #[compio::test]
    async fn rejects_too_much_data_before_the_file() {
        let junk = first_field(upload(PREAMBLE_LIMIT_BYTES, "", 1)).await;
        assert!(junk.is_err());

        let headers = format!("X-Junk: {}\r\n", "x".repeat(PREAMBLE_LIMIT_BYTES));
        assert!(first_field(upload(0, &headers, 1)).await.is_err());
    }
}

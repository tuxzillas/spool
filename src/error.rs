// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use std::borrow::Cow;

use http::Response;
use tako::{StatusCode, body::TakoBody, responder::Responder};
use tempfile::PersistError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("internal server error")]
    Persist(#[from] PersistError),

    #[error("internal server error")]
    Io(#[from] std::io::Error),

    #[error("internal server error")]
    Database(#[from] complite::Error),

    #[error("internal server error")]
    Anyhow(#[from] anyhow::Error),

    #[error("{public_message}")]
    Status {
        code: StatusCode,
        public_message: &'static str,
        log_message: &'static str,
    },
}

// `StatusCode` and tuples do not implement `std::error::Error`, so `#[from]` cannot generate these.
impl From<StatusCode> for Error {
    fn from(code: StatusCode) -> Self {
        Self::Status {
            code,
            public_message: "an error occurred",
            log_message: "no error message provided",
        }
    }
}

impl From<(StatusCode, &'static str)> for Error {
    fn from((code, message): (StatusCode, &'static str)) -> Self {
        Self::Status {
            code,
            public_message: message,
            log_message: message,
        }
    }
}

impl From<(StatusCode, &'static str, &'static str)> for Error {
    fn from((code, message, log_message): (StatusCode, &'static str, &'static str)) -> Self {
        Self::Status {
            code,
            public_message: message,
            log_message,
        }
    }
}

impl Responder for Error {
    fn into_response(self) -> Response<TakoBody> {
        let (code, log_message) = match &self {
            Self::Status {
                code, log_message, ..
            } => (*code, Cow::Borrowed(*log_message)),
            err => (
                StatusCode::INTERNAL_SERVER_ERROR,
                std::error::Error::source(err)
                    .map_or_else(|| err.to_string(), ToString::to_string)
                    .into(),
            ),
        };

        tracing::error!(code = %code, "{log_message}");

        (code, self.to_string()).into_response()
    }
}

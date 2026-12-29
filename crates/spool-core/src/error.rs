// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use complite::Error as DatabaseError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Database(#[from] DatabaseError),

    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("initialization failed: {0}")]
    Initialization(#[source] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

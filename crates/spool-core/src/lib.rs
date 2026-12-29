// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

mod database;
mod error;

pub use database::connect::connect_db;

pub use database::connect::Database;

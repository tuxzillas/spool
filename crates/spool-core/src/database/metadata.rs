// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use crate::Database;

impl Database {
    pub async fn insert_file(
        &self,
        hash: &str,
        mimetype: &str,
        file_size_bytes: i64,
    ) -> Result<bool, complite::Error> {
        let Database::Sqlite(pool) = self;
        spool_sqlite::insert_file(pool, hash, mimetype, file_size_bytes).await
    }

    pub async fn get_file_metadata(&self, hash: &str) -> Result<Option<String>, complite::Error> {
        let Database::Sqlite(pool) = self;
        spool_sqlite::get_file_metadata(pool, hash).await
    }
}

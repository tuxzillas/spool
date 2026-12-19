// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use complite::{Database, OptionalExt};

pub async fn get_file_metadata(
    db: &Database,
    hash: &str,
) -> Result<Option<String>, complite::Error> {
    let result: Option<String> = db
        .query_row(
            r"
        SELECT mimetype
        FROM files
        WHERE hash_filename = ?1
        ",
            (hash.to_string(),),
            |row| row.get(0),
        )
        .await
        .optional()?;

    Ok(result)
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::get_file_metadata;
    use complite::Database;

    async fn test_db() -> Database {
        let db = Database::connect(":memory:", complite::DatabaseConfig::default())
            .await
            .expect("in-memory database should connect");
        db.execute_batch(
            r"
            CREATE TABLE files (
                hash_filename TEXT PRIMARY KEY,
                mimetype TEXT NOT NULL,
                file_size_bytes BIGINT NOT NULL,
                created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            ",
        )
        .await
        .expect("migrations should succeed");
        db
    }

    #[compio::test]
    async fn returns_mimetype_for_known_hash() {
        let db = test_db().await;
        db.execute(
            "INSERT INTO files (hash_filename, mimetype, file_size_bytes) VALUES (?1, ?2, ?3)",
            ("abc123".to_string(), "image/png".to_string(), 42_i64),
        )
        .await
        .expect("file fixture should insert");

        let mimetype = get_file_metadata(&db, "abc123")
            .await
            .expect("metadata query should succeed");

        assert_eq!(mimetype.as_deref(), Some("image/png"));
    }

    #[compio::test]
    async fn returns_none_for_unknown_hash() {
        let db = test_db().await;

        let mimetype = get_file_metadata(&db, "missing")
            .await
            .expect("metadata query should succeed");

        assert_eq!(mimetype, None);
    }
}

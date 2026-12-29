// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use complite::Database;

pub async fn insert_file(
    db: &Database,
    hash: &str,
    mimetype: &str,
    file_size_bytes: i64,
) -> Result<bool, complite::Error> {
    let affected = db
        .execute(
            r"
        INSERT INTO files (
            hash_filename,
            mimetype,
            file_size_bytes
        )
        VALUES (?1, ?2, ?3)
        ON CONFLICT(hash_filename) DO NOTHING
        ",
            (hash.to_string(), mimetype.to_string(), file_size_bytes),
        )
        .await?;

    Ok(affected > 0)
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::insert_file;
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
    async fn inserts_new_file() {
        let db = test_db().await;

        let inserted = insert_file(&db, "abc123", "text/plain", 12)
            .await
            .expect("file insert should succeed");

        assert!(inserted);
    }

    #[compio::test]
    async fn duplicate_hash_does_not_replace_file() {
        let db = test_db().await;
        assert!(
            insert_file(&db, "abc123", "text/plain", 12)
                .await
                .expect("first insert should succeed")
        );

        let inserted = insert_file(&db, "abc123", "image/png", 99)
            .await
            .expect("conflicting insert should be ignored");

        assert!(!inserted);
        let row: (String, i64) = db
            .query_row(
                "SELECT mimetype, file_size_bytes FROM files WHERE hash_filename = ?1",
                ("abc123".to_string(),),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .await
            .expect("original row should remain");
        assert_eq!(row, ("text/plain".to_owned(), 12));
    }
}

// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use crate::error::{Error, Result};
use complite::{Database as CompliteDatabase, DatabaseConfig, Error as CompliteError};

#[derive(Clone)]
pub enum Database {
    Sqlite(CompliteDatabase),
}

pub async fn connect_db(database_url: &str, config: &DatabaseConfig) -> Result<Database> {
    if let Some(path) = database_url.strip_prefix("sqlite://") {
        // Remove query parameters if present (e.g. ?mode=rwc)
        let path = path.split('?').next().unwrap_or(path);
        let path = if path.is_empty() { ":memory:" } else { path };
        Ok(Database::Sqlite(connect_sqlite(path, config).await?))
    } else {
        Err(Error::Database(CompliteError::InvalidConfig(
            "unsupported DATABASE_URL".into(),
        )))
    }
}

async fn connect_sqlite(path: &str, config: &DatabaseConfig) -> Result<CompliteDatabase> {
    let db = CompliteDatabase::connect(path, config.clone()).await?;
    spool_sqlite::migrate(&db).await?;
    Ok(db)
}

use std::error::Error;

use complite::{Database as CompliteDatabase, DatabaseConfig};
use sqlx::{PgPool, postgres::PgPoolOptions};

#[derive(Clone)]
pub enum Database {
    Sqlite(CompliteDatabase),
    Postgres(PgPool),
}

pub async fn connect_db(
    database_url: &str,
    config: &DatabaseConfig,
) -> Result<Database, Box<dyn Error>> {
    if database_url.starts_with("postgres://") || database_url.starts_with("postgresql://") {
        Ok(Database::Postgres(connect_postgres(database_url).await?))
    } else if database_url.starts_with("sqlite://") {
        let path = database_url
            .strip_prefix("sqlite://")
            .unwrap_or(database_url);
        // Remove query parameters if present (e.g. ?mode=rwc)
        let path = path.split('?').next().unwrap_or(path);
        let path = if path.is_empty() { ":memory:" } else { path };
        Ok(Database::Sqlite(connect_sqlite(path, config).await?))
    } else {
        Err("Unsupported DATABASE_URL".into())
    }
}

async fn connect_sqlite(
    path: &str,
    config: &DatabaseConfig,
) -> Result<CompliteDatabase, Box<dyn Error>> {
    let db = CompliteDatabase::connect(path, config.clone()).await?;
    Ok(db)
}

async fn connect_postgres(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new().connect(database_url).await
}

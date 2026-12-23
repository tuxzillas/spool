use std::error::Error;

use complite::{Database as CompliteDatabase, DatabaseConfig};

#[derive(Clone)]
pub enum Database {
    Sqlite(CompliteDatabase),
}

pub async fn connect_db(
    database_url: &str,
    config: &DatabaseConfig,
) -> Result<Database, Box<dyn Error>> {
    if let Some(path) = database_url.strip_prefix("sqlite://") {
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
    spool_sqlite::migrate(&db).await?;
    Ok(db)
}

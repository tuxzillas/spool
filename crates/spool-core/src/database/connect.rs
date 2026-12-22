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
    spool_sqlite::migrate(&db).await?;
    Ok(db)
}

async fn connect_postgres(database_url: &str) -> Result<PgPool, Box<dyn Error>> {
    let db = PgPoolOptions::new().connect(database_url).await?;
    spool_postgres::migrate(&db).await?;
    Ok(db)
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::connect_db;
    use complite::DatabaseConfig;
    use tempfile::TempDir;

    #[compio::test]
    async fn new_database_is_usable_and_survives_reconnect() {
        let directory = TempDir::new().expect("temporary directory should be created");
        let url = format!("sqlite://{}", directory.path().join("spool.db").display());

        let db = connect_db(&url, &DatabaseConfig::default())
            .await
            .expect("new database should connect");
        assert!(
            db.insert_file("abc123", "text/plain", 12)
                .await
                .expect("tables should exist")
        );
        drop(db);

        let db = connect_db(&url, &DatabaseConfig::default())
            .await
            .expect("existing database should reconnect");
        let mimetype = db
            .get_file_metadata("abc123")
            .await
            .expect("metadata query should succeed");
        assert_eq!(mimetype.as_deref(), Some("text/plain"));
    }

    #[compio::test]
    async fn postgres_works_on_compio() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            return;
        };
        let db = connect_db(&url, &DatabaseConfig::default())
            .await
            .expect("test database should connect");
        db.insert_file("compio-postgres", "text/plain", 12)
            .await
            .expect("tables should exist");
        let mimetype = db
            .get_file_metadata("compio-postgres")
            .await
            .expect("metadata query should succeed");
        assert_eq!(mimetype.as_deref(), Some("text/plain"));
    }
}

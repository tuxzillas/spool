use complite::{Database, DatabaseConfig};

#[compio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = DatabaseConfig {
        reader_threads: Some(4),
        busy_timeout_millis: Some(5_000),
        synchronous: Some("NORMAL".to_string()),
    };

    let db = Database::connect(":memory:", config).await?;

    db.execute_batch(
        "CREATE TABLE users (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL
        );",
    )
    .await?;

    db.transaction(|tx| {
        tx.execute("INSERT INTO users (name) VALUES (?1)", ("Alice",))?;
        tx.execute("INSERT INTO users (name) VALUES (?1)", ("Bob",))?;
        Ok(())
    })
    .await?;

    let users: Vec<(i64, String)> = db
        .query_map("SELECT id, name FROM users ORDER BY id", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .await?;

    println!("Users ({} reader threads): {:?}", db.reader_count(), users);

    db.close().await?;
    Ok(())
}

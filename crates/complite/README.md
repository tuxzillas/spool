# complite

An async SQLite library crate for the [`compio`](https://crates.io/crates/compio) runtime using [`rusqlite`](https://crates.io/crates/rusqlite).

## Architecture

- **Configurable reader thread pool**: Spawns `reader_threads` dedicated OS threads, each holding a read-only `rusqlite::Connection` (`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`) pulling read jobs from a shared `async-channel` queue.
- **Single dedicated writer thread**: Spawns one OS thread holding a read-write `rusqlite::Connection` so writes are serialized cleanly without lock contention.
- **WAL mode**: File-backed databases are initialized with `PRAGMA journal_mode = WAL`, allowing concurrent reads across all reader threads alongside writes.
- **Non-blocking `compio` integration**: Async operations send closures to the worker threads and `.await` `futures_channel::oneshot` completions without blocking the `compio` reactor thread.

## Usage

```rust
use complite::{Database, DatabaseConfig};

#[compio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = DatabaseConfig {
        reader_threads: Some(4),
        busy_timeout_millis: Some(5_000),
        synchronous: Some("NORMAL".to_string()),
    };

    let db = Database::connect("app.db", config).await?;

    db.execute_batch("CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY, name TEXT NOT NULL);")
        .await?;

    db.execute("INSERT INTO items (name) VALUES (?1)", ("widget".to_string(),))
        .await?;

    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM items", (), |row| row.get(0))
        .await?;

    println!("Item count: {count}");
    db.close().await?;
    Ok(())
}
```

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::ThreadId;
use std::time::Duration;

use complite::{Database, DatabaseConfig, Error};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("complite_{prefix}_{pid}_{id}.db"));
        Self { path }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let wal = PathBuf::from(format!("{}-wal", self.path.display()));
        let shm = PathBuf::from(format!("{}-shm", self.path.display()));
        let _ = std::fs::remove_file(wal);
        let _ = std::fs::remove_file(shm);
    }
}

#[compio::test]
async fn connects_with_config_and_performs_reads_and_writes() {
    let temp = TempDbFile::new("basic");
    let config = DatabaseConfig {
        reader_threads: Some(3),
        busy_timeout_millis: Some(2_500),
        synchronous: Some("NORMAL".to_string()),
    };

    let db = Database::connect(&temp.path, config)
        .await
        .expect("connect should succeed");

    assert_eq!(db.reader_count(), 3);
    assert_eq!(db.busy_timeout_millis(), 2_500);
    assert_eq!(db.synchronous(), "NORMAL");

    db.execute_batch(
        "CREATE TABLE items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);",
    )
    .await
    .expect("create table");

    let inserted = db
        .execute(
            "INSERT INTO items (name) VALUES (?1)",
            ("alpha".to_string(),),
        )
        .await
        .expect("insert row");
    assert_eq!(inserted, 1);

    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM items", (), |row| row.get(0))
        .await
        .expect("query count");
    assert_eq!(count, 1);

    let names: Vec<String> = db
        .query_map("SELECT name FROM items ORDER BY id", (), |row| row.get(0))
        .await
        .expect("query names");
    assert_eq!(names, vec!["alpha".to_string()]);

    let journal_mode: String = db
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .await
        .expect("query journal_mode");
    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

    db.close().await.expect("close should succeed");
}

#[compio::test]
async fn spawns_multiple_reader_threads_and_single_writer_thread() {
    let temp = TempDbFile::new("threads");
    let config = DatabaseConfig {
        reader_threads: Some(4),
        busy_timeout_millis: Some(5_000),
        synchronous: Some("NORMAL".to_string()),
    };

    let db = Database::connect(&temp.path, config)
        .await
        .expect("connect should succeed");

    db.execute_batch("CREATE TABLE nums (v INTEGER NOT NULL); INSERT INTO nums (v) VALUES (1);")
        .await
        .expect("seed table");

    // Verify all writes hit the exact same writer thread.
    let mut writer_handles = Vec::new();
    for _ in 0..8 {
        let db_clone = db.clone();
        writer_handles.push(compio::runtime::spawn(async move {
            db_clone
                .write(|_conn| Ok(std::thread::current().id()))
                .await
                .expect("write task")
        }));
    }

    let mut writer_ids = HashSet::new();
    for h in writer_handles {
        writer_ids.insert(h.await.unwrap());
    }
    assert_eq!(writer_ids.len(), 1, "writes must run on a single thread");

    // Hold reader threads briefly so concurrent reads distribute across the 4 reader threads.
    let mut reader_handles = Vec::new();
    for _ in 0..16 {
        let db_clone = db.clone();
        reader_handles.push(compio::runtime::spawn(async move {
            db_clone
                .read(|conn| {
                    std::thread::sleep(Duration::from_millis(25));
                    let v: i64 = conn.query_row("SELECT v FROM nums LIMIT 1", (), |r| r.get(0))?;
                    assert_eq!(v, 1);
                    Ok(std::thread::current().id())
                })
                .await
                .expect("read task")
        }));
    }

    let mut reader_ids: HashSet<ThreadId> = HashSet::new();
    for h in reader_handles {
        reader_ids.insert(h.await.unwrap());
    }

    assert!(
        reader_ids.len() > 1,
        "expected concurrent reads to use multiple reader threads, got {:?}",
        reader_ids
    );
    assert!(
        reader_ids.len() <= 4,
        "expected at most 4 reader threads, got {}",
        reader_ids.len()
    );
    for id in &reader_ids {
        assert!(
            !writer_ids.contains(id),
            "reader thread should be distinct from writer thread"
        );
    }

    db.close().await.expect("close");
}

#[compio::test]
async fn reader_threads_enforce_read_only() {
    let temp = TempDbFile::new("readonly");
    let db = Database::connect(&temp.path, DatabaseConfig::new().with_reader_threads(2))
        .await
        .expect("connect");

    db.execute_batch("CREATE TABLE t (x INTEGER);")
        .await
        .expect("create");

    let err = db
        .read(|conn| conn.execute("INSERT INTO t (x) VALUES (1)", ()))
        .await
        .expect_err("write inside read() must fail");

    assert!(matches!(err, Error::Sqlite(_)));
    db.close().await.expect("close");
}

#[compio::test]
async fn transaction_commits_and_rolls_back() {
    let temp = TempDbFile::new("tx");
    let db = Database::open(&temp.path).await.expect("open");

    db.execute_batch("CREATE TABLE accounts (id INTEGER PRIMARY KEY, balance INTEGER NOT NULL);")
        .await
        .expect("create table");

    db.transaction(|tx| {
        tx.execute("INSERT INTO accounts (id, balance) VALUES (1, 100)", ())?;
        tx.execute("INSERT INTO accounts (id, balance) VALUES (2, 200)", ())?;
        Ok(())
    })
    .await
    .expect("commit tx");

    let res: Result<(), Error> = db
        .transaction(|tx| {
            tx.execute("UPDATE accounts SET balance = 999 WHERE id = 1", ())?;
            Err(complite::rusqlite::Error::InvalidQuery)
        })
        .await;
    assert!(res.is_err());

    let balance: i64 = db
        .query_row("SELECT balance FROM accounts WHERE id = 1", (), |r| {
            r.get(0)
        })
        .await
        .expect("read balance");
    assert_eq!(balance, 100);

    db.close().await.expect("close");
}

#[compio::test]
async fn in_memory_shares_state_across_writer_and_readers() {
    let db = Database::connect(
        ":memory:",
        DatabaseConfig {
            reader_threads: Some(2),
            busy_timeout_millis: Some(1_000),
            synchronous: None,
        },
    )
    .await
    .expect("connect memory db");

    db.execute_batch("CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);")
        .await
        .expect("create table");
    db.execute(
        "INSERT INTO kv (k, v) VALUES (?1, ?2)",
        ("hello".to_string(), "world".to_string()),
    )
    .await
    .expect("insert");

    let val: String = db
        .query_row(
            "SELECT v FROM kv WHERE k = ?1",
            ("hello".to_string(),),
            |row| row.get(0),
        )
        .await
        .expect("select");
    assert_eq!(val, "world");

    db.close().await.expect("close");
}

#[compio::test]
async fn rejects_invalid_config_and_returns_closed_after_shutdown() {
    let zero_readers = DatabaseConfig {
        reader_threads: Some(0),
        busy_timeout_millis: None,
        synchronous: None,
    };
    let err = Database::connect(":memory:", zero_readers)
        .await
        .err()
        .expect("0 reader threads should fail");
    assert!(matches!(err, Error::InvalidConfig(_)));

    let bad_sync = DatabaseConfig {
        reader_threads: Some(1),
        busy_timeout_millis: None,
        synchronous: Some("INVALID_MODE".to_string()),
    };
    let err = Database::connect(":memory:", bad_sync)
        .await
        .err()
        .expect("invalid synchronous mode should fail");
    assert!(matches!(err, Error::InvalidConfig(_)));

    let db = Database::connect(":memory:", DatabaseConfig::new().with_reader_threads(1))
        .await
        .expect("connect");
    db.close().await.expect("close");

    let after_close = db.read(|_| Ok(1)).await;
    assert!(matches!(after_close, Err(Error::Closed)));
}

#[compio::test]
async fn repeated_queries_survive_schema_changes() {
    let temp = TempDbFile::new("cache");
    let db = Database::connect(&temp.path, DatabaseConfig::new().with_reader_threads(1))
        .await
        .expect("connect");
    db.execute_batch("CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1);")
        .await
        .expect("create");

    let columns = |db: Database| async move {
        db.query_row("SELECT * FROM t", (), |row| Ok(row.as_ref().column_count()))
            .await
            .expect("select")
    };
    assert_eq!(columns(db.clone()).await, 1);
    db.execute_batch("ALTER TABLE t ADD COLUMN b INTEGER DEFAULT 2;")
        .await
        .expect("alter");
    assert_eq!(columns(db.clone()).await, 2);

    for id in 0..3_i64 {
        db.execute("INSERT INTO t (a, b) VALUES (?1, ?2)", (id, id * 10))
            .await
            .expect("insert");
    }
    let rows: Vec<i64> = db
        .query_map("SELECT b FROM t WHERE b >= ?1 ORDER BY b", (10_i64,), |r| {
            r.get(0)
        })
        .await
        .expect("query");
    assert_eq!(rows, vec![10, 20]);

    db.close().await.expect("close");
}

#[compio::test]
async fn keeps_working_after_a_query_panics() {
    let temp = TempDbFile::new("panic");
    let db = Database::connect(&temp.path, DatabaseConfig::new().with_reader_threads(1))
        .await
        .expect("connect");
    db.execute_batch("CREATE TABLE t (a INTEGER);")
        .await
        .expect("create");

    let write: Result<(), Error> = db
        .transaction(|tx| {
            tx.execute("INSERT INTO t VALUES (1)", ())?;
            panic!("boom")
        })
        .await;
    assert!(write.is_err());
    let read: Result<(), Error> = db.read(|_| panic!("boom")).await;
    assert!(read.is_err());

    db.execute("INSERT INTO t VALUES (2)", ())
        .await
        .expect("writer should still work");
    let rows: Vec<i64> = db
        .query_map("SELECT a FROM t", (), |row| row.get(0))
        .await
        .expect("reader should still work");
    assert_eq!(rows, vec![2]);

    db.close().await.expect("close");
}

#[compio::test]
async fn skips_reads_nobody_is_waiting_for() {
    let db = Database::connect(":memory:", DatabaseConfig::new().with_reader_threads(1))
        .await
        .expect("connect");
    static RAN: AtomicU64 = AtomicU64::new(0);

    // keep the only reader busy so the next read has to queue
    let busy = compio::runtime::spawn({
        let db = db.clone();
        async move {
            db.read(|_| {
                std::thread::sleep(Duration::from_millis(200));
                Ok(())
            })
            .await
        }
    });
    compio::time::sleep(Duration::from_millis(50)).await;
    let queued = db.read(|_| {
        RAN.fetch_add(1, Ordering::Relaxed);
        Ok(())
    });
    assert!(compio::time::timeout(Duration::from_millis(20), queued)
        .await
        .is_err());

    busy.await.unwrap().expect("busy read");
    db.read(|_| Ok(())).await.expect("next read");
    assert_eq!(RAN.load(Ordering::Relaxed), 0);
    db.close().await.expect("close");
}

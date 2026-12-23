use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use futures_channel::oneshot;
use rusqlite::{Connection, OpenFlags, Params, Row, Transaction};

use crate::config::{DatabaseConfig, ResolvedConfig};
use crate::error::{Error, Result};

static MEM_DB_COUNTER: AtomicU64 = AtomicU64::new(0);

type ReadJob = Box<dyn FnOnce(&Connection) + Send + 'static>;
type WriteJob = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

#[derive(Clone)]
enum TargetDb {
    File(PathBuf),
    MemoryUri(String),
}

impl TargetDb {
    fn from_path(path: &Path) -> Self {
        if path == Path::new(":memory:") {
            let id = MEM_DB_COUNTER.fetch_add(1, Ordering::Relaxed);
            Self::MemoryUri(format!("file:complite_mem_{id}?mode=memory&cache=shared"))
        } else {
            Self::File(path.to_path_buf())
        }
    }

    fn open_writer(&self) -> rusqlite::Result<Connection> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        match self {
            Self::File(path) => Connection::open_with_flags(path, flags),
            Self::MemoryUri(uri) => Connection::open_with_flags(uri, flags),
        }
    }

    fn open_reader(&self) -> rusqlite::Result<Connection> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        match self {
            Self::File(path) => Connection::open_with_flags(path, flags),
            Self::MemoryUri(uri) => Connection::open_with_flags(uri, flags),
        }
    }

    fn is_memory(&self) -> bool {
        matches!(self, Self::MemoryUri(_))
    }
}

struct DatabaseInner {
    read_tx: async_channel::Sender<ReadJob>,
    write_tx: async_channel::Sender<WriteJob>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    config: ResolvedConfig,
}

impl Drop for DatabaseInner {
    fn drop(&mut self) {
        let handles = close_and_take_handles(&self.read_tx, &self.write_tx, &self.threads);
        for handle in handles {
            let _ = handle.join();
        }
    }
}

/// Asynchronous SQLite database handle for `compio`.
///
/// Internally maintains:
/// - A configurable pool of dedicated reader OS threads, each holding a read-only `rusqlite::Connection`.
/// - A single dedicated writer OS thread holding a read-write `rusqlite::Connection`.
///
/// Cloning [`Database`] is cheap and shares the same underlying worker pools.
#[derive(Clone)]
pub struct Database {
    inner: Arc<DatabaseInner>,
}

impl Database {
    /// Connects to a SQLite database at `path` using the given [`DatabaseConfig`],
    /// spawning one writer thread and `reader_threads` reader threads.
    ///
    /// Pass `":memory:"` for an in-memory database shared across the writer and reader pool.
    pub async fn connect(path: impl AsRef<Path>, config: DatabaseConfig) -> Result<Self> {
        let resolved = config.resolve()?;
        let target = TargetDb::from_path(path.as_ref());

        let (write_tx, write_rx) = async_channel::unbounded::<WriteJob>();
        let (read_tx, read_rx) = async_channel::unbounded::<ReadJob>();

        let mut handles = Vec::with_capacity(resolved.reader_threads as usize + 1);

        let (writer_handle, writer_init_rx) =
            spawn_writer_thread(target.clone(), resolved.clone(), write_rx)?;
        handles.push(writer_handle);

        match writer_init_rx.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                write_tx.close();
                read_tx.close();
                let _ = join_handles_async(handles).await;
                return Err(err);
            }
            Err(_) => {
                write_tx.close();
                read_tx.close();
                let _ = join_handles_async(handles).await;
                return Err(Error::Closed);
            }
        }

        let mut reader_inits = Vec::with_capacity(resolved.reader_threads as usize);
        for idx in 0..resolved.reader_threads {
            match spawn_reader_thread(
                idx,
                target.clone(),
                resolved.busy_timeout_millis,
                read_rx.clone(),
            ) {
                Ok((handle, init_rx)) => {
                    handles.push(handle);
                    reader_inits.push(init_rx);
                }
                Err(err) => {
                    write_tx.close();
                    read_tx.close();
                    let _ = join_handles_async(handles).await;
                    return Err(err);
                }
            }
        }

        for init_rx in reader_inits {
            match init_rx.await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    write_tx.close();
                    read_tx.close();
                    let _ = join_handles_async(handles).await;
                    return Err(err);
                }
                Err(_) => {
                    write_tx.close();
                    read_tx.close();
                    let _ = join_handles_async(handles).await;
                    return Err(Error::Closed);
                }
            }
        }

        Ok(Self {
            inner: Arc::new(DatabaseInner {
                read_tx,
                write_tx,
                threads: Mutex::new(handles),
                config: resolved,
            }),
        })
    }

    /// Connects to a SQLite database at `path` using [`DatabaseConfig::default()`].
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::connect(path, DatabaseConfig::default()).await
    }

    /// Returns the number of spawned reader threads in the pool.
    pub fn reader_count(&self) -> u32 {
        self.inner.config.reader_threads
    }

    /// Returns the configured busy timeout in milliseconds.
    pub fn busy_timeout_millis(&self) -> u64 {
        self.inner.config.busy_timeout_millis
    }

    /// Returns the configured `PRAGMA synchronous` value.
    pub fn synchronous(&self) -> &str {
        &self.inner.config.synchronous
    }

    /// Executes a read-only closure on one of the reader pool threads.
    pub async fn read<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let (resp_tx, resp_rx) = oneshot::channel();
        let job: ReadJob = Box::new(move |conn: &Connection| {
            // caller is gone, skip the work
            if resp_tx.is_canceled() {
                return;
            }
            let result = f(conn).map_err(Error::Sqlite);
            let _ = resp_tx.send(result);
        });

        self.inner
            .read_tx
            .send(job)
            .await
            .map_err(|_| Error::Closed)?;

        resp_rx.await.map_err(|_| Error::Closed)?
    }

    /// Executes a write closure on the dedicated writer thread.
    pub async fn write<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let (resp_tx, resp_rx) = oneshot::channel();
        let job: WriteJob = Box::new(move |conn: &mut Connection| {
            let result = f(conn).map_err(Error::Sqlite);
            let _ = resp_tx.send(result);
        });

        self.inner
            .write_tx
            .send(job)
            .await
            .map_err(|_| Error::Closed)?;

        resp_rx.await.map_err(|_| Error::Closed)?
    }

    /// Runs `f` inside a SQLite transaction on the dedicated writer thread.
    ///
    /// Commits automatically when `f` returns `Ok`, or rolls back if `f` returns `Err`.
    pub async fn transaction<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.write(move |conn| {
            let tx = conn.transaction()?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }

    /// Executes a SQL statement with parameters on the dedicated writer thread,
    /// returning the number of affected rows.
    pub async fn execute<P>(&self, sql: impl Into<String>, params: P) -> Result<usize>
    where
        P: Params + Send + 'static,
    {
        let sql = sql.into();
        self.write(move |conn| conn.prepare_cached(&sql)?.execute(params))
            .await
    }

    /// Executes a batch of SQL statements on the dedicated writer thread.
    pub async fn execute_batch(&self, sql: impl Into<String>) -> Result<()> {
        let sql = sql.into();
        self.write(move |conn| conn.execute_batch(&sql)).await
    }

    /// Executes a query expected to return a single row on the reader thread pool.
    pub async fn query_row<P, F, T>(&self, sql: impl Into<String>, params: P, f: F) -> Result<T>
    where
        P: Params + Send + 'static,
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let sql = sql.into();
        self.read(move |conn| conn.prepare_cached(&sql)?.query_row(params, f))
            .await
    }

    /// Executes a query and maps every resulting row into a `Vec<T>` on the reader thread pool.
    pub async fn query_map<P, F, T>(
        &self,
        sql: impl Into<String>,
        params: P,
        f: F,
    ) -> Result<Vec<T>>
    where
        P: Params + Send + 'static,
        F: FnMut(&Row<'_>) -> rusqlite::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let sql = sql.into();
        self.read(move |conn| {
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params, f)?;
            rows.collect::<rusqlite::Result<Vec<T>>>()
        })
        .await
    }

    /// Gracefully closes the channel queues and waits for all reader and writer threads to exit.
    ///
    /// Subsequent operations on any clone of this [`Database`] will return [`Error::Closed`].
    pub async fn close(&self) -> Result<()> {
        let handles = close_and_take_handles(
            &self.inner.read_tx,
            &self.inner.write_tx,
            &self.inner.threads,
        );
        join_handles_async(handles).await
    }
}

fn spawn_writer_thread(
    target: TargetDb,
    config: ResolvedConfig,
    write_rx: async_channel::Receiver<WriteJob>,
) -> Result<(JoinHandle<()>, oneshot::Receiver<Result<()>>)> {
    let (init_tx, init_rx) = oneshot::channel();
    let handle = std::thread::Builder::new()
        .name("compio-sqlite-writer".to_string())
        .spawn(move || {
            let mut conn = match init_writer_connection(&target, &config) {
                Ok(conn) => {
                    let _ = init_tx.send(Ok(()));
                    conn
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            while let Ok(job) = write_rx.recv_blocking() {
                // a panic only fails its own query, not the whole thread
                let _ = catch_unwind(AssertUnwindSafe(|| job(&mut conn)));
            }
        })
        .map_err(Error::ThreadSpawn)?;

    Ok((handle, init_rx))
}

fn spawn_reader_thread(
    idx: u32,
    target: TargetDb,
    busy_timeout_millis: u64,
    read_rx: async_channel::Receiver<ReadJob>,
) -> Result<(JoinHandle<()>, oneshot::Receiver<Result<()>>)> {
    let (init_tx, init_rx) = oneshot::channel();
    let handle = std::thread::Builder::new()
        .name(format!("compio-sqlite-reader-{idx}"))
        .spawn(move || {
            let conn = match init_reader_connection(&target, busy_timeout_millis) {
                Ok(conn) => {
                    let _ = init_tx.send(Ok(()));
                    conn
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            while let Ok(job) = read_rx.recv_blocking() {
                let _ = catch_unwind(AssertUnwindSafe(|| job(&conn)));
            }
        })
        .map_err(Error::ThreadSpawn)?;

    Ok((handle, init_rx))
}

fn init_writer_connection(target: &TargetDb, config: &ResolvedConfig) -> Result<Connection> {
    let conn = target.open_writer()?;
    conn.busy_timeout(Duration::from_millis(config.busy_timeout_millis))?;
    if !target.is_memory() {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", &config.synchronous)?;
    Ok(conn)
}

fn init_reader_connection(target: &TargetDb, busy_timeout_millis: u64) -> Result<Connection> {
    let conn = target.open_reader()?;
    conn.busy_timeout(Duration::from_millis(busy_timeout_millis))?;
    conn.pragma_update(None, "query_only", true)?;
    Ok(conn)
}

fn close_and_take_handles(
    read_tx: &async_channel::Sender<ReadJob>,
    write_tx: &async_channel::Sender<WriteJob>,
    threads: &Mutex<Vec<JoinHandle<()>>>,
) -> Vec<JoinHandle<()>> {
    read_tx.close();
    write_tx.close();
    let mut guard = threads
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    std::mem::take(&mut *guard)
}

async fn join_handles_async(handles: Vec<JoinHandle<()>>) -> Result<()> {
    if handles.is_empty() {
        return Ok(());
    }

    if let Some(rt) = compio::runtime::Runtime::try_current() {
        let _ = rt
            .spawn_blocking(move || {
                for handle in handles {
                    let _ = handle.join();
                }
            })
            .await;
        return Ok(());
    }

    let (done_tx, done_rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("compio-sqlite-shutdown".to_string())
        .spawn(move || {
            for handle in handles {
                let _ = handle.join();
            }
            let _ = done_tx.send(());
        })
        .map_err(Error::ThreadSpawn)?;

    let _ = done_rx.await;
    Ok(())
}

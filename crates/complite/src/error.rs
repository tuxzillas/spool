use std::fmt;

/// Error type returned by [`Database`](crate::Database) operations.
#[derive(Debug)]
pub enum Error {
    /// An error returned by `rusqlite` / SQLite.
    Sqlite(rusqlite::Error),
    /// Invalid configuration in [`DatabaseConfig`](crate::DatabaseConfig).
    InvalidConfig(String),
    /// Failed to spawn a worker thread.
    ThreadSpawn(std::io::Error),
    /// The database worker pool has been closed or a worker thread terminated unexpectedly.
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "sqlite error: {err}"),
            Self::InvalidConfig(msg) => write!(f, "invalid database configuration: {msg}"),
            Self::ThreadSpawn(err) => write!(f, "failed to spawn database worker thread: {err}"),
            Self::Closed => write!(f, "database pool is closed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(err) => Some(err),
            Self::ThreadSpawn(err) => Some(err),
            Self::InvalidConfig(_) | Self::Closed => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Extension trait or helper for converting `rusqlite::Error` `QueryReturnedNoRows` into `Ok(None)`.
pub trait OptionalExt<T> {
    /// Converts `QueryReturnedNoRows` to `None`, and passes other errors through.
    fn optional(self) -> Result<Option<T>>;
}

impl<T> OptionalExt<T> for std::result::Result<T, rusqlite::Error> {
    fn optional(self) -> Result<Option<T>> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(Error::Sqlite(err)),
        }
    }
}

impl<T> OptionalExt<T> for Result<T> {
    fn optional(self) -> Result<Option<T>> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

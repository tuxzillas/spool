use crate::error::{Error, Result};

use serde::Deserialize;

const DEFAULT_READER_THREADS: u32 = 4;
const DEFAULT_BUSY_TIMEOUT_MILLIS: u64 = 5_000;
const DEFAULT_SYNCHRONOUS: &str = "NORMAL";
// SQLite stores the timeout as an i32
const MAX_BUSY_TIMEOUT_MILLIS: u64 = i32::MAX as u64;

/// Configuration used when connecting to a SQLite [`Database`](crate::Database).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    /// Number of dedicated reader threads to spawn.
    ///
    /// Defaults to available hardware parallelism (or `4` if unavailable) when `None`.
    pub reader_threads: Option<u32>,
    /// SQLite busy timeout in milliseconds applied to every connection.
    ///
    /// Defaults to `5000` ms when `None`.
    pub busy_timeout_millis: Option<u64>,
    /// SQLite `PRAGMA synchronous` setting (`"OFF"`, `"NORMAL"`, `"FULL"`, `"EXTRA"`).
    ///
    /// Defaults to `"NORMAL"` (recommended for WAL mode) when `None`.
    pub synchronous: Option<String>,
}

impl DatabaseConfig {
    /// Creates a new configuration with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the number of reader threads to spawn.
    pub fn with_reader_threads(mut self, threads: u32) -> Self {
        self.reader_threads = Some(threads);
        self
    }

    /// Sets the SQLite busy timeout in milliseconds.
    pub fn with_busy_timeout_millis(mut self, millis: u64) -> Self {
        self.busy_timeout_millis = Some(millis);
        self
    }

    /// Sets the SQLite `PRAGMA synchronous` mode.
    pub fn with_synchronous(mut self, synchronous: impl Into<String>) -> Self {
        self.synchronous = Some(synchronous.into());
        self
    }

    pub(crate) fn resolve(&self) -> Result<ResolvedConfig> {
        let reader_threads = match self.reader_threads {
            Some(0) => {
                return Err(Error::InvalidConfig(
                    "reader_threads must be at least 1".to_string(),
                ));
            }
            Some(n) => n,
            None => std::thread::available_parallelism()
                .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
                .unwrap_or(DEFAULT_READER_THREADS)
                .max(1),
        };

        let busy_timeout_millis = self
            .busy_timeout_millis
            .unwrap_or(DEFAULT_BUSY_TIMEOUT_MILLIS);
        if busy_timeout_millis > MAX_BUSY_TIMEOUT_MILLIS {
            return Err(Error::InvalidConfig(format!(
                "busy_timeout_millis must be at most {MAX_BUSY_TIMEOUT_MILLIS}"
            )));
        }

        let synchronous = match self.synchronous.as_deref() {
            Some(raw) => normalize_synchronous(raw)?,
            None => DEFAULT_SYNCHRONOUS.to_string(),
        };

        Ok(ResolvedConfig {
            reader_threads,
            busy_timeout_millis,
            synchronous,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedConfig {
    pub(crate) reader_threads: u32,
    pub(crate) busy_timeout_millis: u64,
    pub(crate) synchronous: String,
}

fn normalize_synchronous(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let upper = trimmed.to_ascii_uppercase();
    match upper.as_str() {
        "OFF" | "NORMAL" | "FULL" | "EXTRA" | "0" | "1" | "2" | "3" => Ok(upper),
        _ => Err(Error::InvalidConfig(format!(
            "unsupported synchronous mode '{trimmed}'; expected OFF, NORMAL, FULL, or EXTRA"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{DatabaseConfig, MAX_BUSY_TIMEOUT_MILLIS};
    use serde::de::value::{Error, MapDeserializer};
    use serde::Deserialize;

    #[test]
    fn rejects_misspelled_settings() {
        let settings = MapDeserializer::<_, Error>::new([("raeder_threads", 4_u32)].into_iter());
        let error = DatabaseConfig::deserialize(settings).unwrap_err();
        assert!(error.to_string().contains("unknown field `raeder_threads`"));
    }

    #[test]
    fn rejects_bad_values() {
        for config in [
            DatabaseConfig::new().with_synchronous("nuhuh"),
            DatabaseConfig::new().with_synchronous(""),
            DatabaseConfig::new().with_reader_threads(0),
            DatabaseConfig::new().with_busy_timeout_millis(MAX_BUSY_TIMEOUT_MILLIS + 1),
        ] {
            assert!(config.resolve().is_err(), "{config:?}");
        }

        for config in [
            DatabaseConfig::new(),
            DatabaseConfig::new().with_synchronous("normal"),
            DatabaseConfig::new().with_busy_timeout_millis(MAX_BUSY_TIMEOUT_MILLIS),
        ] {
            assert!(config.resolve().is_ok(), "{config:?}");
        }
    }
}

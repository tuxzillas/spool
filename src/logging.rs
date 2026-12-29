// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use serde::Deserialize;
use std::{fmt::Debug, fs::OpenOptions, path::PathBuf, sync::Arc};
use tracing::{
    Event, Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    filter::{EnvFilter, LevelFilter},
    fmt,
    layer::Context,
    prelude::*,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogOutput {
    #[default]
    Stdout,
    File,
    Both,
    Off,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub output: LogOutput,
    /// Only used when `output` is `file` or `both`.
    pub file: PathBuf,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            output: LogOutput::default(),
            file: PathBuf::from("spool.log"),
        }
    }
}

/// Starts logging to wherever `config` says.
///
/// # Errors
///
/// Returns an error if the log file cannot be opened.
pub fn init_logging(config: &LoggingConfig) -> Result<(), Box<dyn std::error::Error>> {
    subscriber(config)?.try_init()?;
    Ok(())
}

fn subscriber(
    config: &LoggingConfig,
) -> Result<impl Subscriber + Send + Sync + use<>, Box<dyn std::error::Error>> {
    let file = matches!(config.output, LogOutput::File | LogOutput::Both)
        .then(|| {
            // append so a restart keeps the old logs
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&config.file)
        })
        .transpose()
        .map_err(|error| format!("cannot open log file {}: {error}", config.file.display()))?
        .map(|file| fmt::layer().with_ansi(false).with_writer(Arc::new(file)));

    let stdout = matches!(config.output, LogOutput::Stdout | LogOutput::Both).then(fmt::layer);

    Ok(tracing_subscriber::registry()
        .with(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .with(HideIdleTimeouts)
        .with(file)
        .with(stdout))
}

/// Browsers keep connections open after a request in case they need them again.
/// tako logs an error each time one of those gets closed for being idle.
struct HideIdleTimeouts;

impl<S: Subscriber> Layer<S> for HideIdleTimeouts {
    fn event_enabled(&self, event: &Event<'_>, _: Context<'_, S>) -> bool {
        if !event.metadata().target().starts_with("tako_rs_server") {
            return true;
        }

        let mut message = Message(String::new());
        event.record(&mut message);
        !message.0.ends_with("read header from client timeout")
    }
}

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

#[allow(clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::{LogOutput, LoggingConfig, subscriber};
    use tempfile::TempDir;

    fn parse(config: &str) -> Result<LoggingConfig, toml::de::Error> {
        toml::from_str(config)
    }

    #[test]
    fn parses_every_output() {
        for (value, output) in [
            ("stdout", LogOutput::Stdout),
            ("file", LogOutput::File),
            ("both", LogOutput::Both),
            ("off", LogOutput::Off),
        ] {
            let config = parse(&format!("output = \"{value}\"")).expect("output should parse");
            assert_eq!(config.output, output);
        }

        assert_eq!(
            parse("").expect("empty config should parse").output,
            LogOutput::Stdout
        );
        assert!(parse("output = \"flie\"").is_err());
        assert!(parse("ouput = \"file\"").is_err());
    }

    #[test]
    fn keeps_old_logs_when_reopened() {
        let directory = TempDir::new().expect("temporary directory should be created");
        let config = LoggingConfig {
            output: LogOutput::File,
            file: directory.path().join("spool.log"),
        };

        for message in ["first run", "second run"] {
            let subscriber = subscriber(&config).expect("log file should open");
            tracing::subscriber::with_default(subscriber, || tracing::error!("{message}"));
        }

        let logs = std::fs::read_to_string(&config.file).expect("log file should be readable");
        assert!(logs.contains("first run"));
        assert!(logs.contains("second run"));
        // no color codes
        assert!(!logs.contains('\u{1b}'));
    }

    #[test]
    fn hides_idle_timeouts_but_not_other_connection_errors() {
        let directory = TempDir::new().expect("temporary directory should be created");
        let config = LoggingConfig {
            output: LogOutput::File,
            file: directory.path().join("spool.log"),
        };

        let subscriber = subscriber(&config).expect("log file should open");
        tracing::subscriber::with_default(subscriber, || {
            for error in ["read header from client timeout", "connection reset"] {
                tracing::error!(
                    target: "tako_rs_server::server_compio::connection",
                    "Error serving connection: {error}"
                );
            }
        });

        let logs = std::fs::read_to_string(&config.file).expect("log file should be readable");
        assert_eq!(logs.lines().count(), 1, "{logs}");
        assert!(logs.contains("connection reset"));
    }

    #[test]
    fn only_creates_the_file_when_needed() {
        let directory = TempDir::new().expect("temporary directory should be created");
        for output in [LogOutput::Stdout, LogOutput::Off] {
            let config = LoggingConfig {
                output,
                file: directory.path().join("spool.log"),
            };
            assert!(subscriber(&config).is_ok());
            assert!(!config.file.exists());
        }

        let config = LoggingConfig {
            output: LogOutput::File,
            file: directory.path().join("missing").join("spool.log"),
        };
        assert!(subscriber(&config).is_err());
    }
}

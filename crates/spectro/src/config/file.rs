//! File-appender settings: where local log files go, how they roll
//! over, and how many are kept.
//!
//! The appender is configured on the builder with
//! [`ConfigBuilder::file_appender`](super::ConfigBuilder::file_appender)
//! and writes one JSON log line per event (with `trace_id`/`span_id`
//! when the event is inside a span, like the console JSON format).
//! There is no environment-variable form: the log directory is a local
//! path, so it is a builder-only setting.

use std::path::PathBuf;

/// How the log file rolls over to a new file.
///
/// Non-exhaustive: new rollover schedules may be added in a minor
/// release, so match on it with a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rotation {
    /// Start a new file at each UTC midnight:
    /// `<prefix>.YYYY-MM-DD.log`. UTC is used so the boundary does not
    /// depend on the machine's time zone or daylight-saving rules.
    #[default]
    Daily,
    /// Never roll over: a single `<prefix>.log` grows without bound.
    /// Useful for short-lived runs; do not use it for a daemon.
    Never,
}

/// Settings for the rolling file log appender.
///
/// Construct with [`FileAppenderConfig::builder`]. The directory is the
/// only required setting: it must be set, or building the appender at
/// init fails with an invalid-config error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAppenderConfig {
    /// Directory the log files are written to. Created if missing.
    /// Empty means "unset" and fails init.
    pub(crate) directory: PathBuf,
    /// File-name stem: `<prefix>.YYYY-MM-DD.log` for daily rotation,
    /// `<prefix>.log` when rotation is off.
    pub(crate) prefix: String,
    /// When a new file is started.
    pub(crate) rotation: Rotation,
    /// How many daily files to keep, including the current one; `0`
    /// keeps everything. Only applies to [`Rotation::Daily`]: with
    /// [`Rotation::Never`] there is a single file, so nothing is pruned.
    pub(crate) keep_files: usize,
}

impl Default for FileAppenderConfig {
    fn default() -> Self {
        Self {
            directory: PathBuf::new(),
            prefix: "spectro".to_string(),
            rotation: Rotation::Daily,
            // One week of daily files: bounded disk for a dev service
            // without deleting yesterday's logs.
            keep_files: 7,
        }
    }
}

impl FileAppenderConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> FileAppenderConfigBuilder {
        FileAppenderConfigBuilder::default()
    }
}

/// Builder for [`FileAppenderConfig`].
#[derive(Debug, Clone, Default)]
pub struct FileAppenderConfigBuilder {
    config: FileAppenderConfig,
}

impl FileAppenderConfigBuilder {
    /// Create a new builder with defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the directory the log files are written to. Required:
    /// init fails if it is never set. The directory is created if it
    /// does not exist yet.
    #[must_use]
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.config.directory = directory.into();
        self
    }

    /// Set the file-name stem. Defaults to `"spectro"`.
    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.config.prefix = prefix.into();
        self
    }

    /// Set when a new file is started. Defaults to [`Rotation::Daily`].
    #[must_use]
    pub fn rotation(mut self, rotation: Rotation) -> Self {
        self.config.rotation = rotation;
        self
    }

    /// Set how many daily files to keep, including the current one.
    /// `0` keeps everything. Defaults to 7. Only applies to
    /// [`Rotation::Daily`].
    #[must_use]
    pub fn keep_files(mut self, count: usize) -> Self {
        self.config.keep_files = count;
        self
    }

    /// Build the file-appender configuration.
    #[must_use]
    pub fn build(self) -> FileAppenderConfig {
        self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_defaults() {
        let config = FileAppenderConfig::builder().build();
        assert!(config.directory.as_os_str().is_empty());
        assert_eq!(config.prefix, "spectro");
        assert_eq!(config.rotation, Rotation::Daily);
        assert_eq!(config.keep_files, 7);
    }

    #[test]
    fn builder_sets_every_field() {
        let config = FileAppenderConfig::builder()
            .directory("/var/log/my-service")
            .prefix("my-service")
            .rotation(Rotation::Never)
            .keep_files(0)
            .build();
        assert_eq!(config.directory, PathBuf::from("/var/log/my-service"));
        assert_eq!(config.prefix, "my-service");
        assert_eq!(config.rotation, Rotation::Never);
        assert_eq!(config.keep_files, 0);
    }
}

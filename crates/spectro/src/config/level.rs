//! Log level and console output format.

use std::str::FromStr;

/// Log level for filtering output.
///
/// Exhaustive by design: the five levels are a closed set, shared with
/// `tracing` and `log`, so matching on it never needs a wildcard arm.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Finest-grained level.
    Trace,
    /// Debugging information.
    Debug,
    /// Informational messages (default).
    #[default]
    Info,
    /// Warnings.
    Warn,
    /// Errors.
    Error,
}

impl Level {
    /// Returns the string representation.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl FromStr for Level {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "trace" => Ok(Self::Trace),
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" | "warning" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            other => Err(format!("unknown log level: {other}")),
        }
    }
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Output format for console/stdout logs.
///
/// Non-exhaustive: new formats may be added in a minor release, so match
/// on it with a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    /// Human-readable pretty format: the auto-detected default when
    /// stdout is a TTY.
    #[default]
    Pretty,
    /// Compact single-line format; only used when explicitly configured.
    Compact,
    /// JSON format for structured logging: the auto-detected default
    /// when stdout is not a TTY.
    Json,
}

/// Resolve the effective console format for a resolved configuration.
///
/// An explicitly configured format always wins. Otherwise the format is
/// auto-detected from the output stream: pretty on a TTY (a human is
/// reading), structured JSON elsewhere (logs are piped to a collector).
/// `is_tty` must describe stdout, the stream the console layer writes to.
///
/// # Example
///
/// ```
/// use spectro::config::level::{Format, resolve_format};
///
/// assert_eq!(resolve_format(true, None), Format::Pretty);
/// assert_eq!(resolve_format(false, None), Format::Json);
/// assert_eq!(resolve_format(false, Some(Format::Pretty)), Format::Pretty);
/// ```
pub fn resolve_format(is_tty: bool, configured: Option<Format>) -> Format {
    match configured {
        Some(format) => format,
        None if is_tty => Format::Pretty,
        None => Format::Json,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_level_parsing() {
        assert_eq!("info".parse::<Level>().unwrap(), Level::Info);
        assert_eq!("WARNING".parse::<Level>().unwrap(), Level::Warn);
        assert!("invalid".parse::<Level>().is_err());
    }

    #[test]
    fn log_level_ordering() {
        assert!(Level::Trace < Level::Debug);
        assert!(Level::Debug < Level::Info);
        assert!(Level::Info < Level::Warn);
        assert!(Level::Warn < Level::Error);
    }

    #[test]
    fn resolve_format_auto_detects_from_tty() {
        assert_eq!(resolve_format(true, None), Format::Pretty);
        assert_eq!(resolve_format(false, None), Format::Json);
    }

    #[test]
    fn resolve_format_explicit_wins() {
        for format in [Format::Pretty, Format::Compact, Format::Json] {
            assert_eq!(resolve_format(true, Some(format)), format);
            assert_eq!(resolve_format(false, Some(format)), format);
        }
    }
}

//! How one signal is exported, selectable per signal.

use std::str::FromStr;

/// How one signal is exported.
///
/// Selected per signal with the `OTEL_TRACES_EXPORTER`,
/// `OTEL_METRICS_EXPORTER`, and `OTEL_LOGS_EXPORTER` environment variables
/// (`otlp`, `console`, `none`, plus `prometheus` for metrics), or with the
/// signal builder's `exporter_kind` method.
///
/// Non-exhaustive: new exporter kinds may be added in a minor release,
/// so match on it with a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExporterKind {
    /// Export over OTLP (default). Needs an endpoint, or nothing is sent.
    #[default]
    Otlp,
    /// Keep the signal local: console output only, no OTLP export.
    Console,
    /// Disable the signal entirely.
    Disabled,
    /// Export via Prometheus scraping (metrics only).
    ///
    /// Rendered by the `prometheus` module: a mountable `/metrics`
    /// handler plus an optional standalone listener (`:9464`).
    Prometheus,
}

impl ExporterKind {
    /// Returns the environment-variable name for this kind.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Otlp => "otlp",
            Self::Console => "console",
            Self::Disabled => "none",
            Self::Prometheus => "prometheus",
        }
    }
}

impl FromStr for ExporterKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "otlp" => Ok(Self::Otlp),
            "console" => Ok(Self::Console),
            "none" => Ok(Self::Disabled),
            "prometheus" => Ok(Self::Prometheus),
            other => Err(format!("unknown exporter: {other}")),
        }
    }
}

impl std::fmt::Display for ExporterKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

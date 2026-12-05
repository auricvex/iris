//! Per-signal configuration: tracing, metrics, and logs.

use std::time::Duration;

use super::Sampling;

/// Tracing-specific configuration.
#[derive(Debug, Clone, Default)]
pub struct TracingConfig {
    pub(crate) sampling: Sampling,
}

impl TracingConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> TracingConfigBuilder {
        TracingConfigBuilder::new()
    }
}

/// Builder for [`TracingConfig`].
#[derive(Debug, Clone, Default)]
pub struct TracingConfigBuilder {
    config: TracingConfig,
}

impl TracingConfigBuilder {
    /// Create a new builder with defaults.
    #[must_use]
    pub fn new() -> Self {
        Self { config: TracingConfig::default() }
    }

    /// Set the sampling strategy.
    #[must_use]
    pub fn sampling(mut self, strategy: Sampling) -> Self {
        self.config.sampling = strategy;
        self
    }

    /// Build the tracing configuration.
    #[must_use]
    pub fn build(self) -> TracingConfig {
        self.config
    }
}

/// Metrics-specific configuration.
#[derive(Debug, Clone)]
pub struct MetricsConfig {
    pub(crate) export_interval: Duration,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self { export_interval: Duration::from_secs(60) }
    }
}

impl MetricsConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> MetricsConfigBuilder {
        MetricsConfigBuilder::new()
    }
}

/// Builder for [`MetricsConfig`].
#[derive(Debug, Clone, Default)]
pub struct MetricsConfigBuilder {
    config: MetricsConfig,
}

impl MetricsConfigBuilder {
    /// Create a new builder with defaults.
    #[must_use]
    pub fn new() -> Self {
        Self { config: MetricsConfig::default() }
    }

    /// Set the metrics export interval.
    #[must_use]
    pub const fn export_interval(mut self, interval: Duration) -> Self {
        self.config.export_interval = interval;
        self
    }

    /// Build the metrics configuration.
    #[must_use]
    pub fn build(self) -> MetricsConfig {
        self.config
    }
}

/// Log-specific configuration.
///
/// Empty for now: it reserves the slot for future log options. Batch
/// settings for the log pipeline arrive in a later milestone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogsConfig;

impl LogsConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> LogsConfigBuilder {
        LogsConfigBuilder::new()
    }
}

/// Builder for [`LogsConfig`].
#[derive(Debug, Clone, Copy, Default)]
pub struct LogsConfigBuilder;

impl LogsConfigBuilder {
    /// Create a new builder.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Build the log configuration.
    #[must_use]
    pub const fn build(self) -> LogsConfig {
        LogsConfig
    }
}

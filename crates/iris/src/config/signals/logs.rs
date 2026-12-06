//! Log-specific configuration: per-signal exporter, batching.

use std::time::Duration;

use super::ExporterKind;
use crate::config::Exporter;
use crate::config::batch::BatchSettings;

/// Log-specific configuration.
#[derive(Debug, Clone, Default)]
pub struct LogsConfig {
    /// Per-signal exporter override; `None` means "use the global exporter".
    pub(crate) exporter: Option<Exporter>,
    /// Per-signal export kind; `None` means "from the environment, else OTLP".
    pub(crate) exporter_kind: Option<ExporterKind>,
    /// Batch processor settings; unset fields use the SDK defaults.
    ///
    /// The log pipeline has no export-timeout or concurrent-export knob
    /// in SDK 0.33 (see [`BatchSettings`]), so only schedule delay,
    /// queue size, and batch size are settable here.
    pub(crate) batch: BatchSettings,
}

impl LogsConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> LogsConfigBuilder {
        LogsConfigBuilder::new()
    }
}

/// Builder for [`LogsConfig`].
#[derive(Debug, Clone, Default)]
pub struct LogsConfigBuilder {
    config: LogsConfig,
}

impl LogsConfigBuilder {
    /// Create a new builder.
    #[must_use]
    pub fn new() -> Self {
        Self { config: LogsConfig::default() }
    }

    /// Override the exporter for logs only. Without this, logs use the
    /// global exporter (builder or `OTEL_EXPORTER_OTLP_*`).
    #[must_use]
    pub fn exporter(mut self, exporter: Exporter) -> Self {
        self.config.exporter = Some(exporter);
        self
    }

    /// Set how logs are exported (`otlp`, `console`, or `none`).
    #[must_use]
    pub fn exporter_kind(mut self, kind: ExporterKind) -> Self {
        self.config.exporter_kind = Some(kind);
        self
    }

    /// Set the delay between consecutive log batch exports.
    #[must_use]
    pub fn batch_schedule_delay(mut self, delay: Duration) -> Self {
        self.config.batch.schedule_delay = Some(delay);
        self
    }

    /// Set the maximum queued logs.
    #[must_use]
    pub fn batch_max_queue_size(mut self, size: usize) -> Self {
        self.config.batch.max_queue_size = Some(size);
        self
    }

    /// Set the maximum logs per batch.
    #[must_use]
    pub fn batch_max_export_batch_size(mut self, size: usize) -> Self {
        self.config.batch.max_export_batch_size = Some(size);
        self
    }

    /// Build the log configuration.
    #[must_use]
    pub fn build(self) -> LogsConfig {
        self.config
    }
}

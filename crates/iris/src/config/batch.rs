//! Batch processor settings shared by the trace and log pipelines.
//!
//! Every field is optional: `None` means "use the SDK default", which is
//! the spec default unless the matching `OTEL_BSP_*` / `OTEL_BLRP_*`
//! environment variable sets it. Builder methods and environment variables
//! write the same fields, so precedence stays builder > env > default.

use std::time::Duration;

/// Batch processor settings for one signal pipeline.
///
/// Constructed by the signal builders or from environment variables; see
/// [`TracingConfigBuilder`](super::TracingConfigBuilder) and
/// [`LogsConfigBuilder`](super::LogsConfigBuilder).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BatchSettings {
    /// Delay between consecutive batch exports (`OTEL_BSP_SCHEDULE_DELAY`
    /// for traces, `OTEL_BLRP_SCHEDULE_DELAY` for logs).
    pub(crate) schedule_delay: Option<Duration>,
    /// Maximum time to export one batch (`OTEL_BSP_EXPORT_TIMEOUT`).
    ///
    /// Traces only: SDK 0.33 exposes a log export timeout only behind the
    /// experimental async log-processor feature, so the log pipeline has
    /// no equivalent field and `OTEL_BLRP_EXPORT_TIMEOUT` is not honoured.
    pub(crate) export_timeout: Option<Duration>,
    /// Maximum queued spans or logs (`OTEL_BSP_MAX_QUEUE_SIZE` /
    /// `OTEL_BLRP_MAX_QUEUE_SIZE`). A full queue drops and counts; it
    /// never backpressures the request path.
    pub(crate) max_queue_size: Option<usize>,
    /// Maximum spans or logs per batch (`OTEL_BSP_MAX_EXPORT_BATCH_SIZE` /
    /// `OTEL_BLRP_MAX_EXPORT_BATCH_SIZE`).
    pub(crate) max_export_batch_size: Option<usize>,
    /// Maximum concurrent exports, traces only
    /// (`OTEL_BSP_MAX_CONCURRENT_EXPORTS`).
    pub(crate) max_concurrent_exports: Option<usize>,
}

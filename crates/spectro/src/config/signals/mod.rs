//! Per-signal configuration: tracing, metrics, and logs.
//!
//! Each signal has its own sub-config with an optional per-signal exporter
//! override and an optional export kind. `None` on an optional field means
//! "unset": the value comes from the matching environment variable, then
//! the default. A builder-set value always wins over the environment.

mod exporter_kind;
mod logs;
mod metrics;
mod tracing;

pub use exporter_kind::ExporterKind;
pub use logs::{LogsConfig, LogsConfigBuilder};
pub use metrics::{MetricsConfig, MetricsConfigBuilder, View};
pub(crate) use tracing::SpanLimits;
pub use tracing::{TracingConfig, TracingConfigBuilder};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn exporter_kind_parsing() {
        assert_eq!("otlp".parse::<ExporterKind>().unwrap(), ExporterKind::Otlp);
        assert_eq!("CONSOLE".parse::<ExporterKind>().unwrap(), ExporterKind::Console);
        assert_eq!("none".parse::<ExporterKind>().unwrap(), ExporterKind::Disabled);
        assert_eq!("prometheus".parse::<ExporterKind>().unwrap(), ExporterKind::Prometheus);
        assert!("datadog".parse::<ExporterKind>().is_err());
    }

    #[test]
    fn tracing_builder_sets_batch_and_limits() {
        let tracing = TracingConfig::builder()
            .batch_schedule_delay(Duration::from_millis(250))
            .batch_max_queue_size(512)
            .attribute_count_limit(32)
            .span_attribute_count_limit(64)
            .build();
        assert_eq!(tracing.batch.schedule_delay, Some(Duration::from_millis(250)));
        assert_eq!(tracing.batch.max_queue_size, Some(512));
        // The specific limit wins over the generic one set after it.
        assert_eq!(tracing.span_limits.attributes_per_span, Some(64));
        assert_eq!(tracing.span_limits.attributes_per_event, Some(32));
        assert_eq!(tracing.span_limits.attributes_per_link, Some(32));
    }

    #[test]
    fn metrics_builder_interval_is_optional() {
        assert_eq!(MetricsConfig::default().export_interval, None);
        let metrics = MetricsConfig::builder().export_interval(Duration::from_secs(15)).build();
        assert_eq!(metrics.export_interval, Some(Duration::from_secs(15)));
    }

    #[test]
    fn logs_builder_sets_batch() {
        let logs = LogsConfig::builder()
            .batch_schedule_delay(Duration::from_millis(500))
            .batch_max_export_batch_size(256)
            .build();
        assert_eq!(logs.batch.schedule_delay, Some(Duration::from_millis(500)));
        assert_eq!(logs.batch.max_export_batch_size, Some(256));
    }
}

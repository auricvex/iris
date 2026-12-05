//! Per-signal configuration: tracing, metrics, and logs.
//!
//! Each signal has its own sub-config with an optional per-signal exporter
//! override and an optional export kind. `None` on an optional field means
//! "unset": the value comes from the matching environment variable, then
//! the default. A builder-set value always wins over the environment.

use std::str::FromStr;
use std::time::Duration;

use opentelemetry_sdk::metrics::{Aggregation, InstrumentKind};
use opentelemetry_sdk::trace::ShouldSample;

use super::batch::BatchSettings;
use super::sampling::CustomSampler;
use super::{Exporter, Sampling};

/// How one signal is exported.
///
/// Selected per signal with the `OTEL_TRACES_EXPORTER`,
/// `OTEL_METRICS_EXPORTER`, and `OTEL_LOGS_EXPORTER` environment variables
/// (`otlp`, `console`, `none`, plus `prometheus` for metrics), or with the
/// signal builder's `exporter_kind` method.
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
    /// The scrape handler and standalone listener arrive in MS4 (M13);
    /// until then metrics are collected but not exported anywhere.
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

/// Span collection limits.
///
/// `None` on a field means "use the SDK default" (128 for every limit).
/// The generic `OTEL_ATTRIBUTE_COUNT_LIMIT` fills the three attribute
/// limits unless the specific `OTEL_SPAN_ATTRIBUTE_COUNT_LIMIT` overrides
/// the span one; see [`TracingConfigBuilder::attribute_count_limit`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SpanLimits {
    /// Maximum attributes per span (`OTEL_SPAN_ATTRIBUTE_COUNT_LIMIT`).
    pub(crate) attributes_per_span: Option<u32>,
    /// Maximum events per span (`OTEL_SPAN_EVENT_COUNT_LIMIT`).
    pub(crate) events_per_span: Option<u32>,
    /// Maximum links per span (`OTEL_SPAN_LINK_COUNT_LIMIT`).
    pub(crate) links_per_span: Option<u32>,
    /// Maximum attributes per span event (`OTEL_ATTRIBUTE_COUNT_LIMIT`).
    pub(crate) attributes_per_event: Option<u32>,
    /// Maximum attributes per span link (`OTEL_ATTRIBUTE_COUNT_LIMIT`).
    pub(crate) attributes_per_link: Option<u32>,
}

/// Tracing-specific configuration.
#[derive(Debug, Clone, Default)]
pub struct TracingConfig {
    pub(crate) sampling: Sampling,
    /// Per-signal exporter override; `None` means "use the global exporter".
    pub(crate) exporter: Option<Exporter>,
    /// Per-signal export kind; `None` means "from the environment, else OTLP".
    pub(crate) exporter_kind: Option<ExporterKind>,
    /// Batch processor settings; unset fields use the SDK defaults.
    pub(crate) batch: BatchSettings,
    /// Span collection limits; unset fields use the SDK defaults.
    pub(crate) span_limits: SpanLimits,
    /// User-supplied sampler; takes precedence over [`Self::sampling`].
    pub(crate) custom_sampler: Option<CustomSampler>,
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

    /// Set a custom sampler. It takes precedence over any [`Sampling`]
    /// strategy set with [`Self::sampling`] (or from the environment).
    ///
    /// The sampler must implement the SDK's [`ShouldSample`] trait, which
    /// requires `Clone` plus `Debug`; iris re-exports the trait and its
    /// result types so no direct SDK dependency is needed to use it.
    #[must_use]
    pub fn custom_sampler(mut self, sampler: Box<dyn ShouldSample>) -> Self {
        self.config.custom_sampler = Some(CustomSampler::new(sampler));
        self
    }

    /// Override the exporter for traces only. Without this, traces use
    /// the global exporter (builder or `OTEL_EXPORTER_OTLP_*`).
    #[must_use]
    pub fn exporter(mut self, exporter: Exporter) -> Self {
        self.config.exporter = Some(exporter);
        self
    }

    /// Set how traces are exported (`otlp`, `console`, or `none`).
    #[must_use]
    pub fn exporter_kind(mut self, kind: ExporterKind) -> Self {
        self.config.exporter_kind = Some(kind);
        self
    }

    /// Set the delay between consecutive span batch exports.
    #[must_use]
    pub fn batch_schedule_delay(mut self, delay: Duration) -> Self {
        self.config.batch.schedule_delay = Some(delay);
        self
    }

    /// Set the maximum time to export one span batch.
    #[must_use]
    pub fn batch_export_timeout(mut self, timeout: Duration) -> Self {
        self.config.batch.export_timeout = Some(timeout);
        self
    }

    /// Set the maximum queued spans.
    #[must_use]
    pub fn batch_max_queue_size(mut self, size: usize) -> Self {
        self.config.batch.max_queue_size = Some(size);
        self
    }

    /// Set the maximum spans per batch.
    #[must_use]
    pub fn batch_max_export_batch_size(mut self, size: usize) -> Self {
        self.config.batch.max_export_batch_size = Some(size);
        self
    }

    /// Set the maximum concurrent span exports.
    #[must_use]
    pub fn batch_max_concurrent_exports(mut self, count: usize) -> Self {
        self.config.batch.max_concurrent_exports = Some(count);
        self
    }

    /// Set the maximum attributes per span.
    #[must_use]
    pub fn span_attribute_count_limit(mut self, limit: u32) -> Self {
        self.config.span_limits.attributes_per_span = Some(limit);
        self
    }

    /// Set the maximum events per span.
    #[must_use]
    pub fn span_event_count_limit(mut self, limit: u32) -> Self {
        self.config.span_limits.events_per_span = Some(limit);
        self
    }

    /// Set the maximum links per span.
    #[must_use]
    pub fn span_link_count_limit(mut self, limit: u32) -> Self {
        self.config.span_limits.links_per_span = Some(limit);
        self
    }

    /// Set the generic attribute count limit: the maximum attributes per
    /// span, per span event, and per span link, unless a specific limit
    /// above overrides one of them.
    #[must_use]
    pub fn attribute_count_limit(mut self, limit: u32) -> Self {
        self.config.span_limits.attributes_per_span = Some(limit);
        self.config.span_limits.attributes_per_event = Some(limit);
        self.config.span_limits.attributes_per_link = Some(limit);
        self
    }

    /// Build the tracing configuration.
    #[must_use]
    pub fn build(self) -> TracingConfig {
        self.config
    }
}

/// A metrics view: selects instruments and reshapes their exported stream.
///
/// A view matches an instrument when every selector set on it matches:
/// [`View::name`] is an exact instrument-name match and [`View::kind`]
/// restricts the instrument kind. A view with no selectors matches every
/// instrument. All matching views apply (the SDK fans one instrument out
/// to one stream per matching view), so a broad view and a narrow view
/// that both match the same instrument export it twice, under different
/// streams.
///
/// A matched stream keeps the instrument's name, description, and unit
/// unless the view overrides them, and keeps all attributes unless
/// [`View::attribute_keys`] restricts them. Without a view, the SDK
/// default applies: the instrument's own aggregation and a cardinality
/// limit of 2000 distinct attribute combinations per stream; beyond the
/// limit, further combinations fold into one overflow point marked
/// `otel.metric.overflow=true`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// Exact instrument name to match; `None` matches any name.
    pub(crate) name: Option<String>,
    /// Instrument kind to match; `None` matches any kind.
    pub(crate) kind: Option<InstrumentKind>,
    /// Exported stream name; `None` keeps the instrument name.
    pub(crate) rename: Option<String>,
    /// Exported stream description; `None` keeps the instrument description.
    pub(crate) description: Option<String>,
    /// Exported stream unit; `None` keeps the instrument unit.
    pub(crate) unit: Option<String>,
    /// Attribute keys to keep; `None` keeps all attributes.
    pub(crate) attribute_keys: Option<Vec<String>>,
    /// Aggregation override; `None` keeps the instrument default.
    pub(crate) aggregation: Option<Aggregation>,
    /// Cardinality limit override; `None` keeps the 2000 default, or the
    /// global limit set with [`MetricsConfigBuilder::cardinality_limit`].
    pub(crate) cardinality_limit: Option<usize>,
}

impl View {
    /// Create a view with no selectors and no overrides: it matches every
    /// instrument and changes nothing until a selector or override is set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Match only the instrument with this exact name.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Match only instruments of this kind.
    #[must_use]
    pub fn kind(mut self, kind: InstrumentKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Rename matched instruments in the exported stream.
    #[must_use]
    pub fn rename(mut self, name: impl Into<String>) -> Self {
        self.rename = Some(name.into());
        self
    }

    /// Override the description of matched instruments.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Override the unit of matched instruments (for example `"s"` for
    /// durations, per the semantic conventions).
    #[must_use]
    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// Keep only these attribute keys on matched instruments; any other
    /// recorded attribute is dropped from the exported stream.
    #[must_use]
    pub fn attribute_keys(mut self, keys: &[&str]) -> Self {
        self.attribute_keys = Some(keys.iter().map(ToString::to_string).collect());
        self
    }

    /// Override the aggregation of matched instruments.
    #[must_use]
    pub fn aggregation(mut self, aggregation: Aggregation) -> Self {
        self.aggregation = Some(aggregation);
        self
    }

    /// Cap the distinct attribute combinations exported for matched
    /// instruments. Beyond the limit, further combinations fold into one
    /// overflow point marked `otel.metric.overflow=true`. The SDK default
    /// is 2000; a limit of 0 fails init with an invalid-config error.
    #[must_use]
    pub fn cardinality_limit(mut self, limit: usize) -> Self {
        self.cardinality_limit = Some(limit);
        self
    }
}

/// Metrics-specific configuration.
#[derive(Debug, Clone, Default)]
pub struct MetricsConfig {
    /// Export interval; `None` means "from the environment, else 60s".
    pub(crate) export_interval: Option<Duration>,
    /// Per-signal exporter override; `None` means "use the global exporter".
    pub(crate) exporter: Option<Exporter>,
    /// Per-signal export kind; `None` means "from the environment, else OTLP".
    pub(crate) exporter_kind: Option<ExporterKind>,
    /// Views applied to the meter provider, in order. All matching views
    /// apply to an instrument; see [`View`].
    pub(crate) views: Vec<View>,
    /// Default cardinality limit for every view's stream; `None` means the
    /// SDK default of 2000. A view with its own limit wins over this one.
    pub(crate) cardinality_limit: Option<usize>,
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
    pub fn export_interval(mut self, interval: Duration) -> Self {
        self.config.export_interval = Some(interval);
        self
    }

    /// Override the exporter for metrics only. Without this, metrics use
    /// the global exporter (builder or `OTEL_EXPORTER_OTLP_*`).
    #[must_use]
    pub fn exporter(mut self, exporter: Exporter) -> Self {
        self.config.exporter = Some(exporter);
        self
    }

    /// Set how metrics are exported (`otlp`, `console`, `none`, or
    /// `prometheus`).
    #[must_use]
    pub fn exporter_kind(mut self, kind: ExporterKind) -> Self {
        self.config.exporter_kind = Some(kind);
        self
    }

    /// Add a view to the meter provider. Views are applied in the order
    /// added; all matching views apply to an instrument.
    #[must_use]
    pub fn view(mut self, view: View) -> Self {
        self.config.views.push(view);
        self
    }

    /// Set the default cardinality limit for every view's stream: the
    /// maximum distinct attribute combinations exported per stream.
    /// Beyond the limit, further combinations fold into one overflow point
    /// marked `otel.metric.overflow=true`. The default (`None`) is the
    /// SDK default of 2000. A view with its own limit wins over this one.
    /// Instruments matching no view keep the SDK default of 2000: the SDK
    /// has no global limit knob, the limit lives per stream.
    #[must_use]
    pub fn cardinality_limit(mut self, limit: usize) -> Self {
        self.config.cardinality_limit = Some(limit);
        self
    }

    /// Build the metrics configuration.
    #[must_use]
    pub fn build(self) -> MetricsConfig {
        self.config
    }
}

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

#[cfg(test)]
mod tests {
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

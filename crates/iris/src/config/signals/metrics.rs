//! Metrics-specific configuration: export interval, views, cardinality.

use std::time::Duration;

use opentelemetry_sdk::metrics::{Aggregation, InstrumentKind};

use super::ExporterKind;
use crate::config::Exporter;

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

    /// Set the metrics export interval (default 60 s, from
    /// `OTEL_METRIC_EXPORT_INTERVAL` when the builder leaves it unset).
    /// There is no export-timeout knob: `OTEL_METRIC_EXPORT_TIMEOUT`
    /// is not read, because the SDK's periodic reader has no timeout
    /// setter.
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

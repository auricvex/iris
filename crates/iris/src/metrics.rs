//! Metrics handle built on the OpenTelemetry SDK.
//!
//! Provides a [`Metrics`] handle for creating instruments and managing
//! the meter provider lifecycle. The default meter uses the `iris`
//! instrumentation scope; callers that need their own scope should call
//! [`Metrics::meter`] first and build instruments from that meter.
//!
//! # Instruments
//!
//! Synchronous instruments ([`Metrics::counter`], [`Metrics::histogram`],
//! ...) record on the calling thread. Use the `*_builder` methods
//! ([`Metrics::counter_builder`], [`Metrics::histogram_builder`], ...)
//! when an instrument needs a unit or description: units follow the
//! semantic conventions (`s` for durations, `By` for bytes, `1` for
//! dimensionless counts).
//!
//! Observable instruments ([`Metrics::observable_counter`],
//! [`Metrics::observable_gauge`], ...) report through a callback that
//! runs when a reader collects. Keep the returned handle alive for as
//! long as observations should be collected; dropping it unregisters
//! the callback. For an observable with a unit or description, build it
//! from a meter directly: `metrics.meter("scope").u64_observable_gauge(..)`
//! supports `with_unit` and `with_description` before `build()`.
//!
//! # Bound instruments
//!
//! [`Bound`] pairs an instrument with a fixed attribute set, so hot
//! paths record without rebuilding attributes on every call: the
//! attributes are converted once, at bind time. OpenTelemetry
//! instruments are already cheap clones, so a bound handle is purely
//! that cached attribute set plus the instrument — no new aggregation,
//! no background work. Build one with the [`Metrics::bound_counter`]
//! family, or with [`Bound::new`] for an instrument built any other
//! way (a described instrument, or one from a named meter).
//!
//! # Views and cardinality
//!
//! Views ([`View`], configured with [`crate::config::MetricsConfigBuilder::view`])
//! select instruments by name and kind and reshape their exported
//! stream: rename, description, unit, attribute allowlist, aggregation,
//! and a cardinality limit. The cardinality limit defaults to 2000
//! distinct attribute combinations per stream; beyond it, further
//! combinations fold into one overflow point marked
//! `otel.metric.overflow=true`. A global limit
//! ([`crate::config::MetricsConfigBuilder::cardinality_limit`]) applies to every view's
//! stream unless the view sets its own; instruments matching no view
//! keep the SDK default of 2000, because SDK 0.33 has no global limit
//! knob — the limit lives per stream.
//!
//! # Exemplars
//!
//! SDK 0.33 never attaches exemplars: there is no exemplar-filter API
//! (no `ExemplarFilter` type, and `OTEL_METRICS_EXEMPLAR_FILTER` is not
//! read anywhere in the SDK), and every internal aggregator hardcodes
//! an empty exemplar list. There is therefore no exemplar configuration
//! to set — and no dead builder field for one. When the SDK gains a
//! filter, iris will default it to trace-based, keeping only the
//! `trace_id`/`span_id` labels and a label budget of 128 code points.
//!
//! # `metrics`-crate bridge
//!
//! [`MetricsRecorder`] implements the `metrics` crate's `Recorder`, so
//! existing `counter!`/`gauge!`/`histogram!` call sites record into
//! OpenTelemetry instruments. Install it globally with
//! [`Metrics::install_metrics_recorder`], or scope it to one closure
//! with `metrics::with_local_recorder`. See [`MetricsRecorder`] for the
//! mapping rules.
//!
//! # Example
//!
//! ```rust
//! use iris::{Config, ExporterKind, MetricsConfig};
//!
//! let mut guard = Config::builder()
//!     .service_name("doc-example")
//!     .metrics(
//!         MetricsConfig::builder()
//!             .exporter_kind(ExporterKind::Console)
//!             .build(),
//!     )
//!     .init()?;
//! let metrics = guard.metrics().expect("metrics are enabled");
//!
//! // A duration histogram with the semantic-conventions unit (`s`) and a
//! // description, built with the instrument builder.
//! let requests = metrics
//!     .histogram_builder("http.server.request.duration")
//!     .with_unit("s")
//!     .with_description("Duration of HTTP server requests")
//!     .build();
//! requests.record(0.042, &[]);
//!
//! guard.shutdown()?;
//! # Ok::<(), iris::Error>(())
//! ```

mod bridge;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub use bridge::MetricsRecorder;
use opentelemetry::metrics::{
    AsyncInstrument, Counter, Gauge, Histogram, HistogramBuilder, InstrumentBuilder, Meter,
    MeterProvider, ObservableCounter, ObservableGauge, ObservableUpDownCounter, UpDownCounter,
};
use opentelemetry::{Key, KeyValue};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::{
    Instrument, MeterProviderBuilder, PeriodicReader, SdkMeterProvider, Stream,
};

use crate::config::signals::View;
use crate::config::{Config, ExporterKind, MetricsConfig};
use crate::error::{Error, Result};

/// Metrics provider handle.
///
/// Holds the underlying [`SdkMeterProvider`] and a default [`Meter`] in
/// the `iris` scope. Cloning is cheap: the provider is `Arc`-wrapped and
/// the meter is itself a cheap handle.
#[derive(Clone)]
pub struct Metrics {
    provider: Arc<SdkMeterProvider>,
    meter: Meter,
}

impl fmt::Debug for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `Meter` does not implement `Debug`, so the fields' internals
        // cannot be printed; the struct name alone is the stable output.
        f.debug_struct("Metrics").finish_non_exhaustive()
    }
}

impl Metrics {
    /// Creates a metrics handle from configuration and a resource.
    ///
    /// For the `otlp` kind, builds the metric exporter, a periodic reader
    /// using the configured export interval (builder, then
    /// `OTEL_METRIC_EXPORT_INTERVAL`, then 60s), and the meter provider.
    /// For the `console` and `prometheus` kinds the provider is built
    /// with no reader: instruments work, but nothing is exported (the
    /// Prometheus scrape handler arrives in MS4).
    ///
    /// Views from the metrics config are applied to the provider in
    /// both cases; an invalid view fails here with
    /// [`Error::invalid_config`] naming the view, instead of being
    /// silently dropped when the first instrument is created.
    ///
    /// # Errors
    ///
    /// Returns [`Error::invalid_config`] when metrics are not configured,
    /// when the kind is `otlp` and no exporter is configured, when no
    /// transport feature (`otlp-http`, `otlp-grpc`, or `otlp-json`) is
    /// enabled, or when a configured view is rejected by the SDK.
    /// Returns an exporter-build error when the exporter cannot be
    /// constructed.
    pub(crate) fn new(config: &Config, resource: Resource) -> Result<Self> {
        let metrics_config: &MetricsConfig = config
            .metrics
            .as_ref()
            .ok_or_else(|| Error::invalid_config("metrics", "metrics are not configured"))?;
        match metrics_config.exporter_kind.unwrap_or(ExporterKind::Otlp) {
            ExporterKind::Disabled => Err(Error::invalid_config("metrics", "metrics are disabled")),
            ExporterKind::Console | ExporterKind::Prometheus => {
                let provider = provider_builder(resource, metrics_config)?.build();
                let meter = provider.meter("iris");
                Ok(Self { provider: Arc::new(provider), meter })
            }
            ExporterKind::Otlp => Self::new_otlp(config, metrics_config, resource),
        }
    }

    /// Build a metrics handle that exports over OTLP.
    fn new_otlp(
        config: &Config,
        metrics_config: &MetricsConfig,
        resource: Resource,
    ) -> Result<Self> {
        let exporter = metrics_config
            .exporter
            .as_ref()
            .or(config.exporter.as_ref())
            .ok_or_else(|| Error::invalid_config("exporter", "no exporter configured"))?;

        #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
        {
            let metric_exporter = crate::transport::build_metric_exporter(exporter)?;
            let reader = PeriodicReader::builder(metric_exporter)
                .with_interval(metrics_config.export_interval.unwrap_or(Duration::from_secs(60)))
                .build();
            let provider = provider_builder(resource, metrics_config)?.with_reader(reader).build();
            let meter = provider.meter("iris");
            Ok(Self { provider: Arc::new(provider), meter })
        }

        #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
        {
            let _ = (metrics_config, exporter, resource);
            Err(Error::invalid_config(
                "exporter",
                "metrics export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
            ))
        }
    }

    /// Build a handle from an already-built provider (tests only).
    #[cfg(test)]
    pub(crate) fn from_provider(provider: SdkMeterProvider) -> Self {
        let meter = provider.meter("iris");
        Self { provider: Arc::new(provider), meter }
    }

    /// Returns a meter with the given instrumentation scope name.
    ///
    /// Use this when instruments should be attributed to a specific crate
    /// or module instead of the default `iris` scope.
    pub fn meter(&self, name: &'static str) -> Meter {
        self.provider.meter(name)
    }

    /// Creates a `u64` counter on the default (`iris`) meter.
    pub fn counter(&self, name: &'static str) -> Counter<u64> {
        self.meter.u64_counter(name).build()
    }

    /// Creates an `f64` counter on the default (`iris`) meter.
    pub fn f64_counter(&self, name: &'static str) -> Counter<f64> {
        self.meter.f64_counter(name).build()
    }

    /// Creates an `f64` histogram on the default (`iris`) meter.
    pub fn histogram(&self, name: &'static str) -> Histogram<f64> {
        self.meter.f64_histogram(name).build()
    }

    /// Creates a `u64` gauge on the default (`iris`) meter.
    pub fn gauge(&self, name: &'static str) -> Gauge<u64> {
        self.meter.u64_gauge(name).build()
    }

    /// Creates an `f64` gauge on the default (`iris`) meter.
    pub fn f64_gauge(&self, name: &'static str) -> Gauge<f64> {
        self.meter.f64_gauge(name).build()
    }

    /// Creates an `i64` up-down counter on the default (`iris`) meter.
    pub fn up_down_counter(&self, name: &'static str) -> UpDownCounter<i64> {
        self.meter.i64_up_down_counter(name).build()
    }

    /// Creates an `f64` up-down counter on the default (`iris`) meter.
    pub fn f64_up_down_counter(&self, name: &'static str) -> UpDownCounter<f64> {
        self.meter.f64_up_down_counter(name).build()
    }

    /// Returns a builder for a `u64` counter, to set its unit and
    /// description before building it. Units follow the semantic
    /// conventions (`s` for durations, `By` for bytes, `1` for counts).
    pub fn counter_builder(&self, name: &'static str) -> InstrumentBuilder<'_, Counter<u64>> {
        self.meter.u64_counter(name)
    }

    /// Returns a builder for an `f64` counter, to set its unit and
    /// description before building it.
    pub fn f64_counter_builder(&self, name: &'static str) -> InstrumentBuilder<'_, Counter<f64>> {
        self.meter.f64_counter(name)
    }

    /// Returns a builder for an `f64` histogram, to set its unit,
    /// description, and bucket boundaries before building it.
    pub fn histogram_builder(&self, name: &'static str) -> HistogramBuilder<'_, Histogram<f64>> {
        self.meter.f64_histogram(name)
    }

    /// Returns a builder for a `u64` gauge, to set its unit and
    /// description before building it.
    pub fn gauge_builder(&self, name: &'static str) -> InstrumentBuilder<'_, Gauge<u64>> {
        self.meter.u64_gauge(name)
    }

    /// Returns a builder for an `f64` gauge, to set its unit and
    /// description before building it.
    pub fn f64_gauge_builder(&self, name: &'static str) -> InstrumentBuilder<'_, Gauge<f64>> {
        self.meter.f64_gauge(name)
    }

    /// Returns a builder for an `i64` up-down counter, to set its unit
    /// and description before building it.
    pub fn up_down_counter_builder(
        &self,
        name: &'static str,
    ) -> InstrumentBuilder<'_, UpDownCounter<i64>> {
        self.meter.i64_up_down_counter(name)
    }

    /// Returns a builder for an `f64` up-down counter, to set its unit
    /// and description before building it.
    pub fn f64_up_down_counter_builder(
        &self,
        name: &'static str,
    ) -> InstrumentBuilder<'_, UpDownCounter<f64>> {
        self.meter.f64_up_down_counter(name)
    }

    /// Creates a `u64` observable counter on the default (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_counter(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<u64>) + Send + Sync + 'static,
    ) -> ObservableCounter<u64> {
        self.meter.u64_observable_counter(name).with_callback(callback).build()
    }

    /// Creates an `f64` observable counter on the default (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_f64_counter(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<f64>) + Send + Sync + 'static,
    ) -> ObservableCounter<f64> {
        self.meter.f64_observable_counter(name).with_callback(callback).build()
    }

    /// Creates a `u64` observable gauge on the default (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_gauge(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<u64>) + Send + Sync + 'static,
    ) -> ObservableGauge<u64> {
        self.meter.u64_observable_gauge(name).with_callback(callback).build()
    }

    /// Creates an `f64` observable gauge on the default (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_f64_gauge(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<f64>) + Send + Sync + 'static,
    ) -> ObservableGauge<f64> {
        self.meter.f64_observable_gauge(name).with_callback(callback).build()
    }

    /// Creates an `i64` observable up-down counter on the default
    /// (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_up_down_counter(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<i64>) + Send + Sync + 'static,
    ) -> ObservableUpDownCounter<i64> {
        self.meter.i64_observable_up_down_counter(name).with_callback(callback).build()
    }

    /// Creates an `f64` observable up-down counter on the default
    /// (`iris`) meter.
    ///
    /// The callback runs when a reader collects: keep the returned
    /// handle alive for as long as observations should be collected;
    /// dropping it unregisters the callback.
    pub fn observable_f64_up_down_counter(
        &self,
        name: &'static str,
        callback: impl Fn(&dyn AsyncInstrument<f64>) + Send + Sync + 'static,
    ) -> ObservableUpDownCounter<f64> {
        self.meter.f64_observable_up_down_counter(name).with_callback(callback).build()
    }

    /// Binds a `u64` counter to a fixed attribute set, for hot paths.
    ///
    /// See [`Bound`] for why binding exists. The attributes are copied
    /// once, at bind time; every [`Bound::add`] reuses them.
    #[must_use]
    pub fn bound_counter(&self, name: &'static str, attrs: Vec<KeyValue>) -> Bound<Counter<u64>> {
        Bound::new(self.counter(name), attrs)
    }

    /// Binds an `f64` counter to a fixed attribute set, for hot paths.
    #[must_use]
    pub fn bound_f64_counter(
        &self,
        name: &'static str,
        attrs: Vec<KeyValue>,
    ) -> Bound<Counter<f64>> {
        Bound::new(self.f64_counter(name), attrs)
    }

    /// Binds an `f64` histogram to a fixed attribute set, for hot paths.
    #[must_use]
    pub fn bound_histogram(
        &self,
        name: &'static str,
        attrs: Vec<KeyValue>,
    ) -> Bound<Histogram<f64>> {
        Bound::new(self.histogram(name), attrs)
    }

    /// Binds a `u64` gauge to a fixed attribute set, for hot paths.
    #[must_use]
    pub fn bound_gauge(&self, name: &'static str, attrs: Vec<KeyValue>) -> Bound<Gauge<u64>> {
        Bound::new(self.gauge(name), attrs)
    }

    /// Binds an `f64` gauge to a fixed attribute set, for hot paths.
    #[must_use]
    pub fn bound_f64_gauge(&self, name: &'static str, attrs: Vec<KeyValue>) -> Bound<Gauge<f64>> {
        Bound::new(self.f64_gauge(name), attrs)
    }

    /// Binds an `i64` up-down counter to a fixed attribute set, for hot
    /// paths.
    #[must_use]
    pub fn bound_up_down_counter(
        &self,
        name: &'static str,
        attrs: Vec<KeyValue>,
    ) -> Bound<UpDownCounter<i64>> {
        Bound::new(self.up_down_counter(name), attrs)
    }

    /// Binds an `f64` up-down counter to a fixed attribute set, for hot
    /// paths.
    #[must_use]
    pub fn bound_f64_up_down_counter(
        &self,
        name: &'static str,
        attrs: Vec<KeyValue>,
    ) -> Bound<UpDownCounter<f64>> {
        Bound::new(self.f64_up_down_counter(name), attrs)
    }

    /// Install the `metrics`-crate recorder bridge as the process-global
    /// recorder, so existing `counter!`/`gauge!`/`histogram!` call sites
    /// record into OpenTelemetry instruments on this handle's provider.
    ///
    /// See [`MetricsRecorder`] for the mapping rules. The recorder holds
    /// a clone of this handle, so it stays usable after the guard is
    /// dropped (until the provider is shut down).
    ///
    /// # Errors
    ///
    /// Returns [`Error::initialization`] when a global recorder is
    /// already installed — it can only be installed once per process.
    /// For tests, build a [`MetricsRecorder`] directly and pass it to
    /// `metrics::with_local_recorder` instead.
    pub fn install_metrics_recorder(&self) -> Result<()> {
        let recorder = MetricsRecorder::new(self);
        ::metrics::set_global_recorder(recorder)
            .map_err(|_| Error::initialization("a metrics recorder is already installed globally"))
    }

    /// Flushes pending measurements from the meter provider.
    ///
    /// Flush errors are reported through the [`Error::shutdown`] variant,
    /// prefixed with `"metrics flush: "`.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider fails to flush.
    pub(crate) fn flush(&self) -> Result<()> {
        self.provider.force_flush().map_err(|e| Error::shutdown(format!("metrics flush: {e}")))
    }

    /// Shuts down the meter provider gracefully.
    ///
    /// # Errors
    ///
    /// Returns an error if the provider fails to shut down.
    pub(crate) fn shutdown(&self) -> Result<()> {
        self.provider.shutdown().map_err(|e| Error::shutdown(format!("metrics shutdown: {e}")))
    }
}

/// A synchronous instrument bound to a fixed attribute set, for hot paths.
///
/// OpenTelemetry instruments are cheap clones, so binding is purely an
/// ergonomic and allocation win: the attributes are stored once, at bind
/// time, instead of being rebuilt (and re-hashed and re-allocated) on
/// every measurement. Record with [`Bound::add`] or [`Bound::record`],
/// depending on the instrument kind; the attributes fixed here are used
/// for every measurement.
///
/// Build one with [`Bound::new`], or with the [`Metrics::bound_counter`]
/// family for the common kinds.
#[derive(Clone)]
pub struct Bound<I> {
    instrument: I,
    attributes: Vec<KeyValue>,
}

impl<I> Bound<I> {
    /// Bind an instrument to a fixed attribute set.
    #[must_use]
    pub fn new(instrument: I, attributes: Vec<KeyValue>) -> Self {
        Self { instrument, attributes }
    }

    /// The attributes fixed at bind time.
    #[must_use]
    pub fn attributes(&self) -> &[KeyValue] {
        &self.attributes
    }
}

impl<I> fmt::Debug for Bound<I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The instrument itself has no `Debug` impl; the attributes are
        // the interesting part.
        f.debug_struct("Bound").field("attributes", &self.attributes).finish_non_exhaustive()
    }
}

impl Bound<Counter<u64>> {
    /// Adds `value` to the counter, using the attributes fixed at bind time.
    pub fn add(&self, value: u64) {
        self.instrument.add(value, &self.attributes);
    }
}

impl Bound<Counter<f64>> {
    /// Adds `value` to the counter, using the attributes fixed at bind time.
    pub fn add(&self, value: f64) {
        self.instrument.add(value, &self.attributes);
    }
}

impl Bound<Histogram<f64>> {
    /// Records `value`, using the attributes fixed at bind time.
    pub fn record(&self, value: f64) {
        self.instrument.record(value, &self.attributes);
    }
}

impl Bound<Gauge<u64>> {
    /// Records `value`, using the attributes fixed at bind time.
    pub fn record(&self, value: u64) {
        self.instrument.record(value, &self.attributes);
    }
}

impl Bound<Gauge<f64>> {
    /// Records `value`, using the attributes fixed at bind time.
    pub fn record(&self, value: f64) {
        self.instrument.record(value, &self.attributes);
    }
}

impl Bound<UpDownCounter<i64>> {
    /// Adds `value` to the up-down counter, using the attributes fixed at bind time.
    pub fn add(&self, value: i64) {
        self.instrument.add(value, &self.attributes);
    }
}

impl Bound<UpDownCounter<f64>> {
    /// Adds `value` to the up-down counter, using the attributes fixed at bind time.
    pub fn add(&self, value: f64) {
        self.instrument.add(value, &self.attributes);
    }
}

/// Build a meter-provider builder with the configured views applied.
///
/// An invalid view fails here with [`Error::invalid_config`] naming the
/// view, instead of being silently dropped when the first instrument is
/// created: each view's stream is built here to validate its unit,
/// cardinality limit, and histogram bucket boundaries.
fn provider_builder(resource: Resource, config: &MetricsConfig) -> Result<MeterProviderBuilder> {
    let mut builder = SdkMeterProvider::builder().with_resource(resource);
    for view in effective_views(config) {
        view_to_stream(&view).map_err(|reason| Error::invalid_config("metrics view", reason))?;
        builder = builder.with_view(view_closure(view));
    }
    Ok(builder)
}

/// The views that take effect for a metrics config.
///
/// Every user view inherits the global cardinality limit when it does
/// not set its own. When no views are configured, the global limit (if
/// set) becomes one catch-all view; otherwise there are no views and the
/// SDK default of 2000 applies everywhere.
fn effective_views(config: &MetricsConfig) -> Vec<View> {
    if config.views.is_empty() {
        return match config.cardinality_limit {
            Some(limit) => vec![View::new().cardinality_limit(limit)],
            None => Vec::new(),
        };
    }
    config
        .views
        .iter()
        .map(|view| {
            let mut view = view.clone();
            if view.cardinality_limit.is_none() {
                view.cardinality_limit = config.cardinality_limit;
            }
            view
        })
        .collect()
}

/// Build the SDK stream for a view, applying its overrides. The stream
/// name, description, and unit fall back to the instrument's own values
/// when the view leaves them unset; that fallback happens in the SDK
/// pipeline, so this only sets what the view overrides.
fn view_to_stream(view: &View) -> std::result::Result<Stream, String> {
    let mut builder = Stream::builder();
    if let Some(name) = &view.rename {
        builder = builder.with_name(name.clone());
    }
    if let Some(description) = &view.description {
        builder = builder.with_description(description.clone());
    }
    if let Some(unit) = &view.unit {
        builder = builder.with_unit(unit.clone());
    }
    if let Some(aggregation) = &view.aggregation {
        builder = builder.with_aggregation(aggregation.clone());
    }
    if let Some(keys) = &view.attribute_keys {
        // The attribute allowlist needs the SDK's
        // `spec_unstable_metrics_views` feature, enabled by the `metrics`
        // cargo feature.
        builder =
            builder.with_allowed_attribute_keys(keys.iter().map(|key| Key::from(key.clone())));
    }
    if let Some(limit) = view.cardinality_limit {
        builder = builder.with_cardinality_limit(limit);
    }
    builder.build().map_err(|error| error.to_string())
}

/// Turn a view into the closure the SDK provider builder expects: it
/// matches by instrument name and kind, then builds the view's stream.
/// A stream that fails to build is treated as "view does not apply",
/// matching the SDK's own documented pattern; invalid views are already
/// rejected by [`provider_builder`], so that cannot happen for a
/// configured view.
fn view_closure(view: View) -> impl Fn(&Instrument) -> Option<Stream> + Send + Sync + 'static {
    move |instrument: &Instrument| {
        if let Some(name) = &view.name {
            if name != instrument.name() {
                return None;
            }
        }
        if let Some(kind) = view.kind {
            if kind != instrument.kind() {
                return None;
            }
        }
        view_to_stream(&view).ok()
    }
}

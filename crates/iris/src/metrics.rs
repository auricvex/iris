//! Metrics handle built on the OpenTelemetry SDK.
//!
//! Provides a [`Metrics`] handle for creating instruments and managing
//! the meter provider lifecycle. The default meter uses the `iris`
//! instrumentation scope; callers that need their own scope should call
//! [`Metrics::meter`] first and build instruments from that meter.

use std::fmt;
use std::sync::Arc;

use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter, MeterProvider, UpDownCounter};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};

use crate::config::{Config, MetricsConfig};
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
    /// Builds the metric exporter, a periodic reader using the configured
    /// export interval, and the meter provider.
    ///
    /// # Errors
    ///
    /// Returns [`Error::invalid_config`] when metrics are not configured,
    /// when no exporter is configured, or when no transport feature
    /// (`otlp-http`, `otlp-grpc`, or `otlp-json`) is enabled. Returns an
    /// exporter-build error when the exporter cannot be constructed.
    pub(crate) fn new(config: &Config, resource: Resource) -> Result<Self> {
        let metrics_config: &MetricsConfig = config
            .metrics
            .as_ref()
            .ok_or_else(|| Error::invalid_config("metrics", "metrics are not configured"))?;
        let exporter = config
            .exporter
            .as_ref()
            .ok_or_else(|| Error::invalid_config("exporter", "no exporter configured"))?;

        #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
        {
            let metric_exporter = crate::transport::build_metric_exporter(exporter)?;
            let reader = PeriodicReader::builder(metric_exporter)
                .with_interval(metrics_config.export_interval)
                .build();
            let provider =
                SdkMeterProvider::builder().with_resource(resource).with_reader(reader).build();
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

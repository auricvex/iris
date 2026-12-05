//! Initialization: [`init_with_config`] and [`ConfigBuilder::init`].
//!
//! The default path is synchronous and needs no async runtime: OTLP/HTTP
//! uses the SDK's blocking client on SDK-owned background threads.
//!
//! Sending is opt-in: if no OTLP endpoint is configured anywhere (builder
//! or environment), initialization still succeeds, but only console output
//! is produced and one clear line says telemetry is not being exported.
//! Nothing is ever sent to the spec's `localhost:4318` default silently.

#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use opentelemetry::KeyValue;
#[cfg(feature = "traces")]
use opentelemetry::trace::TracerProvider as _;
#[cfg(feature = "logs")]
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use opentelemetry_sdk::Resource;
#[cfg(not(feature = "logs"))]
use opentelemetry_sdk::logs::SdkLoggerProvider;
#[cfg(not(feature = "traces"))]
use opentelemetry_sdk::trace::SdkTracerProvider;
#[cfg(feature = "traces")]
use tracing_opentelemetry::OpenTelemetryLayer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry, fmt};

use crate::config::{Config, ConfigBuilder, Format, Sampling};
use crate::error::{Error, Result};
use crate::filter::build_env_filter;
use crate::guard::Guard;

impl ConfigBuilder {
    /// Build the configuration and initialize the observability stack.
    ///
    /// Equivalent to `init_with_config(self.build()?)`.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid (for example a bad
    /// environment variable or an out-of-range sampling ratio), if an
    /// exporter cannot be built, or if a tracing subscriber is already set.
    pub fn init(self) -> Result<Guard> {
        init_with_config(self.build()?)
    }
}

/// Initialize the observability stack with a pre-built configuration.
///
/// Prefer [`ConfigBuilder::init`] for a fluent API. Only the binary calls
/// this, once; libraries must never call it.
///
/// If no OTLP endpoint is configured, initialization succeeds with
/// console-only output and logs one clear line saying telemetry is not
/// being exported.
///
/// # Errors
///
/// Returns an error if the configuration is invalid, if an exporter
/// cannot be built, if a required cargo feature is missing (for example
/// tracing without the `traces` feature, or an endpoint without any
/// transport feature), or if a tracing subscriber is already set.
pub fn init_with_config(config: Config) -> Result<Guard> {
    validate_sampling(&config)?;

    // A signal asked for without its feature is a loud error, never a
    // silent no-op.
    #[cfg(not(feature = "traces"))]
    if config.tracing.is_some() {
        return Err(Error::invalid_config(
            "tracing",
            "tracing requires the 'traces' cargo feature",
        ));
    }
    #[cfg(not(feature = "logs"))]
    if config.logging {
        return Err(Error::invalid_config(
            "logging",
            "log export requires the 'logs' cargo feature",
        ));
    }
    #[cfg(not(feature = "metrics"))]
    if config.metrics.is_some() {
        return Err(Error::invalid_config(
            "metrics",
            "metrics requires the 'metrics' cargo feature",
        ));
    }

    let exporting = config.exporter.as_ref().is_some_and(|exporter| exporter.endpoint.is_some());
    #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
    if exporting {
        return Err(Error::invalid_config(
            "exporter",
            "OTLP export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
        ));
    }

    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    let resource = build_resource(&config);

    // No explicit `LogTracer::init()` here: `try_init()` below installs
    // the `log` bridge itself, with the subscriber's max-level hint so
    // the filter still decides. Installing a logger beforehand makes
    // `try_init()` fail with `SetLoggerError`.

    let mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>> = Vec::new();
    layers.push(Box::new(build_env_filter(&config)));

    if config.enable_console_output {
        match config.output_format {
            Format::Pretty => layers.push(Box::new(fmt::layer().pretty())),
            Format::Compact => layers.push(Box::new(fmt::layer())),
            Format::Json => layers.push(Box::new(fmt::layer().json())),
        }
    }

    #[cfg(feature = "traces")]
    let trace_provider = if config.tracing.is_some() && exporting {
        let provider = crate::tracing::build_tracer_provider(&config, &resource)?;
        let tracer = provider.tracer(config.service_name.clone());
        layers.push(Box::new(OpenTelemetryLayer::new(tracer)));
        Some(provider)
    } else {
        None
    };
    #[cfg(not(feature = "traces"))]
    let trace_provider: Option<SdkTracerProvider> = None;

    #[cfg(feature = "logs")]
    let log_provider = if config.logging && exporting {
        let provider = crate::logs::build_logger_provider(&config, &resource)?;
        layers.push(Box::new(OpenTelemetryTracingBridge::new(&provider)));
        Some(provider)
    } else {
        None
    };
    #[cfg(not(feature = "logs"))]
    let log_provider: Option<SdkLoggerProvider> = None;

    #[cfg(feature = "metrics")]
    let metrics = if config.metrics.is_some() && exporting {
        Some(crate::metrics::Metrics::new(&config, resource)?)
    } else {
        None
    };

    tracing_subscriber::registry()
        .with(layers)
        .try_init()
        .map_err(|_| Error::SubscriberAlreadySet)?;

    if exporting {
        tracing::info!(
            service.name = %config.service_name,
            service.version = %config.service_version,
            environment = %config.environment,
            "Observability initialized",
        );
    } else {
        tracing::info!(
            service.name = %config.service_name,
            service.version = %config.service_version,
            environment = %config.environment,
            "Observability initialized (console only — no OTLP endpoint configured, telemetry is not being exported)",
        );
    }

    Ok(Guard {
        trace_provider,
        log_provider,
        #[cfg(feature = "metrics")]
        metrics,
        service_name: config.service_name,
    })
}

/// Build the `OTel` resource from the resolved configuration.
///
/// The service name is resolved builder > env var > default before this
/// runs, so setting it here cannot silently defeat an env var.
#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
fn build_resource(config: &Config) -> Resource {
    let mut builder = Resource::builder()
        .with_service_name(config.service_name.clone())
        .with_attribute(KeyValue::new("service.version", config.service_version.clone()))
        .with_attribute(KeyValue::new("deployment.environment.name", config.environment.clone()));
    if let Some(namespace) = &config.service_namespace {
        builder = builder.with_attribute(KeyValue::new("service.namespace", namespace.clone()));
    }
    if let Some(instance_id) = &config.service_instance_id {
        builder = builder.with_attribute(KeyValue::new("service.instance.id", instance_id.clone()));
    }
    for (key, value) in &config.custom_attributes {
        builder = builder.with_attribute(KeyValue::new(key.clone(), value.clone()));
    }
    builder.build()
}

/// Reject out-of-range sampling ratios anywhere in the sampling tree.
fn validate_sampling(config: &Config) -> Result<()> {
    if let Some(tracing) = &config.tracing {
        validate_sampling_value(&tracing.sampling)?;
    }
    Ok(())
}

/// Reject a `TraceIdRatio` outside `0.0..=1.0`, recursing into `ParentBased`.
fn validate_sampling_value(sampling: &Sampling) -> Result<()> {
    match sampling {
        Sampling::AlwaysOn | Sampling::AlwaysOff => Ok(()),
        Sampling::TraceIdRatio(ratio) => {
            if ratio.is_finite() && (0.0..=1.0).contains(ratio) {
                Ok(())
            } else {
                Err(Error::invalid_config(
                    "tracing.sampling",
                    "trace_id_ratio must be between 0.0 and 1.0",
                ))
            }
        }
        Sampling::ParentBased(parent) => {
            validate_sampling_value(&parent.root)?;
            validate_sampling_value(&parent.remote_parent_sampled)?;
            validate_sampling_value(&parent.remote_parent_not_sampled)?;
            validate_sampling_value(&parent.local_parent_sampled)?;
            validate_sampling_value(&parent.local_parent_not_sampled)?;
            Ok(())
        }
    }
}

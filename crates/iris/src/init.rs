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

#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
use crate::config::ExporterKind;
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
    check_signal_features(
        config.tracing.is_some(),
        config.logs.is_some(),
        config.metrics.is_some(),
    )?;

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

    // Context propagation is about context flow, not export: install the
    // configured propagators whenever the traces feature is on, even if
    // tracing itself is disabled or console-only.
    #[cfg(feature = "traces")]
    crate::propagate::set_global_propagator(&config);

    // No explicit `LogTracer::init()` here: `try_init()` below installs
    // the `log` bridge itself, with the subscriber's max-level hint so
    // the filter still decides. Installing a logger beforehand makes
    // `try_init()` fail with `SetLoggerError`.

    // Only the traces/logs blocks push extra layers; without those
    // features the binding is never mutated.
    #[cfg_attr(not(any(feature = "traces", feature = "logs")), allow(unused_mut))]
    let mut layers = base_layers(&config);

    #[cfg(feature = "traces")]
    let trace_provider = match config
        .tracing
        .as_ref()
        .map(|tracing| tracing.exporter_kind.unwrap_or(ExporterKind::Otlp))
    {
        Some(ExporterKind::Otlp) if exporting => {
            let provider = crate::tracing::build_tracer_provider(&config, &resource)?;
            let tracer = provider.tracer(config.service_name.clone());
            layers.push(Box::new(OpenTelemetryLayer::new(tracer)));
            Some(provider)
        }
        Some(ExporterKind::Console) => {
            let provider = crate::tracing::build_console_tracer_provider(&config, &resource)?;
            let tracer = provider.tracer(config.service_name.clone());
            layers.push(Box::new(OpenTelemetryLayer::new(tracer)));
            Some(provider)
        }
        _ => None,
    };
    #[cfg(not(feature = "traces"))]
    let trace_provider: Option<SdkTracerProvider> = None;

    #[cfg(feature = "logs")]
    let log_provider =
        match config.logs.as_ref().map(|logs| logs.exporter_kind.unwrap_or(ExporterKind::Otlp)) {
            // Console logs need no provider: the fmt layer prints them.
            Some(ExporterKind::Otlp) if exporting => {
                let provider = crate::logs::build_logger_provider(&config, &resource)?;
                layers.push(Box::new(OpenTelemetryTracingBridge::new(&provider)));
                Some(provider)
            }
            _ => None,
        };
    #[cfg(not(feature = "logs"))]
    let log_provider: Option<SdkLoggerProvider> = None;

    #[cfg(feature = "metrics")]
    let metrics = match config
        .metrics
        .as_ref()
        .map(|metrics| metrics.exporter_kind.unwrap_or(ExporterKind::Otlp))
    {
        Some(ExporterKind::Otlp) if exporting => {
            Some(crate::metrics::Metrics::new(&config, resource)?)
        }
        Some(ExporterKind::Console | ExporterKind::Prometheus) => {
            Some(crate::metrics::Metrics::new(&config, resource)?)
        }
        _ => None,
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

/// Fail loudly when a configured signal lacks its cargo feature, never
/// a silent no-op.
fn check_signal_features(tracing: bool, logs: bool, metrics: bool) -> Result<()> {
    // With every feature on this is a no-op; the binding keeps the
    // parameters used in that configuration too.
    let _ = (tracing, logs, metrics);
    #[cfg(not(feature = "traces"))]
    if tracing {
        return Err(Error::invalid_config(
            "tracing",
            "tracing requires the 'traces' cargo feature",
        ));
    }
    #[cfg(not(feature = "logs"))]
    if logs {
        return Err(Error::invalid_config(
            "logging",
            "log export requires the 'logs' cargo feature",
        ));
    }
    #[cfg(not(feature = "metrics"))]
    if metrics {
        return Err(Error::invalid_config(
            "metrics",
            "metrics requires the 'metrics' cargo feature",
        ));
    }
    Ok(())
}

/// The always-present subscriber layers: the env filter and, when
/// enabled, the console fmt layer.
fn base_layers(config: &Config) -> Vec<Box<dyn Layer<Registry> + Send + Sync>> {
    let mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>> = Vec::new();
    layers.push(Box::new(build_env_filter(config)));

    if config.enable_console_output {
        match config.output_format {
            Format::Pretty => layers.push(Box::new(fmt::layer().pretty())),
            Format::Compact => layers.push(Box::new(fmt::layer())),
            Format::Json => layers.push(Box::new(fmt::layer().json())),
        }
    }
    layers
}

/// Build the `OTel` resource from the resolved configuration.
///
/// The service name is resolved builder > env var > default before this
/// runs, so setting it here cannot silently defeat an env var.
///
/// Detection runs first: `Resource::builder()` already includes the
/// SDK-provided, telemetry, and env detectors
/// (`OTEL_RESOURCE_ATTRIBUTES` / `OTEL_SERVICE_NAME`), and the host, OS,
/// process, container, and Kubernetes detectors are added here. The
/// detectors are best-effort — a detector that finds nothing returns an
/// empty resource, so init never fails because of one — and the explicit
/// attributes below are merged after them, so they win on conflicts.
/// Cloud detectors (AWS/GCP/Azure) are deliberately absent: they are
/// Collector-side (see the design plan, N5).
#[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
fn build_resource(config: &Config) -> Resource {
    let mut builder = Resource::builder()
        .with_detector(Box::new(opentelemetry_resource_detectors::OsResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::HostResourceDetector::default()))
        .with_detector(Box::new(opentelemetry_resource_detectors::ProcessResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::ContainerResourceDetector))
        .with_detector(Box::new(opentelemetry_resource_detectors::K8sResourceDetector))
        .with_service_name(config.service_name.clone())
        .with_attribute(KeyValue::new("service.version", config.service_version.clone()))
        .with_attribute(KeyValue::new("deployment.environment.name", config.environment.clone()));
    if let Some(namespace) = &config.service_namespace {
        builder = builder.with_attribute(KeyValue::new("service.namespace", namespace.clone()));
    }
    // A service instance id is always set: the configured one, or a
    // freshly generated UUID when none was given.
    let instance_id =
        config.service_instance_id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    builder = builder.with_attribute(KeyValue::new("service.instance.id", instance_id));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Read one string resource attribute, if present.
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_string(resource: &Resource, key: &str) -> Option<String> {
        match resource.get(&opentelemetry::Key::from(key.to_string()))? {
            opentelemetry::Value::String(value) => Some(value.as_ref().to_string()),
            _ => None,
        }
    }

    #[test]
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_carries_identity_and_detected_attributes() {
        let config = Config::builder()
            .service_name("test-svc")
            .service_version("1.2.3")
            .environment("staging")
            .namespace("team-a")
            .attribute("custom.key", "custom-value")
            .build()
            .unwrap();
        let resource = build_resource(&config);
        assert_eq!(resource_string(&resource, "service.name").as_deref(), Some("test-svc"));
        assert_eq!(resource_string(&resource, "service.version").as_deref(), Some("1.2.3"));
        assert_eq!(
            resource_string(&resource, "deployment.environment.name").as_deref(),
            Some("staging")
        );
        assert_eq!(resource_string(&resource, "service.namespace").as_deref(), Some("team-a"));
        assert_eq!(resource_string(&resource, "custom.key").as_deref(), Some("custom-value"));
        // Detected attributes: host, OS, and process are always present
        // on a real machine, and the instance id is generated.
        assert!(resource_string(&resource, "host.name").is_some());
        assert!(resource_string(&resource, "os.type").is_some());
        assert!(
            resource.get(&opentelemetry::Key::new("process.pid")).is_some(),
            "process.pid is an integer attribute, not a string"
        );
        let instance_id = resource_string(&resource, "service.instance.id")
            .expect("service.instance.id is always set");
        assert_eq!(instance_id.len(), 36, "a generated UUID: {instance_id}");
        assert_eq!(instance_id.matches('-').count(), 4);
    }

    #[test]
    #[cfg(any(feature = "traces", feature = "logs", feature = "metrics"))]
    fn resource_instance_id_is_stable_when_configured() {
        let config = Config::builder().instance_id("i-123").build().unwrap();
        let resource = build_resource(&config);
        assert_eq!(resource_string(&resource, "service.instance.id").as_deref(), Some("i-123"));
    }
}

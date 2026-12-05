//! Log provider construction.
//!
//! Turns the log section of [`Config`](crate::config::Config) into an
//! SDK logger provider, using the OTLP log exporter built by the transport
//! module, behind the SDK batch processor configured from the resolved
//! batch settings. The `OpenTelemetryTracingBridge` that forwards
//! `tracing` events into the provider is wired up by the crate facade,
//! not here.

use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::{BatchConfigBuilder, BatchLogProcessor, SdkLoggerProvider};

use crate::config::Config;
use crate::config::batch::BatchSettings;
use crate::error::{Error, Result};

/// Translate iris batch settings into an SDK log batch config, starting
/// from the SDK defaults (which already reflect the `OTEL_BLRP_*`
/// environment variables — iris validates those first, in
/// [`ConfigBuilder::build`](crate::config::ConfigBuilder::build)) and
/// overriding only the settings that were set.
///
/// There is no export-timeout knob here: SDK 0.33 only exposes a log
/// export timeout behind the experimental async log-processor feature,
/// so the field is never set for logs.
fn batch_config(settings: &BatchSettings) -> opentelemetry_sdk::logs::BatchConfig {
    let mut builder = BatchConfigBuilder::default();
    if let Some(delay) = settings.schedule_delay {
        builder = builder.with_scheduled_delay(delay);
    }
    if let Some(size) = settings.max_queue_size {
        builder = builder.with_max_queue_size(size);
    }
    if let Some(size) = settings.max_export_batch_size {
        builder = builder.with_max_export_batch_size(size);
    }
    builder.build()
}

/// Build the SDK logger provider for the given configuration.
///
/// The provider uses the OTLP log exporter for the configured exporter,
/// behind the SDK batch processor.
///
/// Fails with [`Error::InvalidConfig`] when logs or the exporter are not
/// configured, or when no transport feature is enabled to export with.
/// The transport check is a backstop: the facade also fails fast in that
/// configuration, so direct callers of this function see the same error.
pub(crate) fn build_logger_provider(
    config: &Config,
    resource: &Resource,
) -> Result<SdkLoggerProvider> {
    let Some(logs) = config.logs.as_ref() else {
        return Err(Error::invalid_config("logs", "logs are not configured"));
    };
    let Some(exporter) = logs.exporter.as_ref().or(config.exporter.as_ref()) else {
        return Err(Error::invalid_config("exporter", "no exporter configured"));
    };
    // Without a transport feature there is no exporter to build, so the
    // provider cannot be constructed. This block must stay cfg-gated along
    // with the construction below: the `log_exporter` binding only exists
    // when a transport feature is enabled.
    #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
    {
        let _ = (logs, exporter);
        return Err(Error::invalid_config(
            "exporter",
            "OTLP export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
        ));
    }
    #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
    {
        let log_exporter = crate::transport::build_log_exporter(exporter)?;
        let processor = BatchLogProcessor::builder(log_exporter)
            .with_batch_config(batch_config(&logs.batch))
            .build();
        Ok(SdkLoggerProvider::builder()
            .with_resource(resource.clone())
            .with_log_processor(processor)
            .build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Exporter;

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "logs"))]
    fn logger_provider_builds_with_custom_batch_settings() {
        let config = Config::builder()
            .service_name("test-svc")
            .exporter(Exporter::builder().endpoint("http://localhost:4318").build())
            .logs(
                crate::config::LogsConfig::builder()
                    .batch_schedule_delay(std::time::Duration::from_millis(500))
                    .batch_max_queue_size(512)
                    .build(),
            )
            .build()
            .unwrap();
        let resource = Resource::builder().with_service_name("test-svc").build();
        let _provider = build_logger_provider(&config, &resource)
            .expect("a provider with custom batch settings must build");
    }
}

//! Log provider construction.
//!
//! Turns the exporter section of [`Config`](crate::config::Config) into an
//! SDK logger provider, using the OTLP log exporter built by the transport
//! module. The `OpenTelemetryTracingBridge` that forwards `tracing` events
//! into the provider is wired up by the crate facade, not here.

use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;

use crate::config::Config;
use crate::error::{Error, Result};

/// Build the SDK logger provider for the given configuration.
///
/// The provider uses the OTLP log exporter for the configured exporter.
/// Logging has no sub-configuration of its own on [`Config`], so only the
/// exporter is required.
///
/// Fails with [`Error::InvalidConfig`] when the exporter is not configured,
/// or when no transport feature is enabled to export with. The transport
/// check is a backstop: the facade also fails fast in that configuration,
/// so direct callers of this function see the same error.
pub(crate) fn build_logger_provider(
    config: &Config,
    resource: &Resource,
) -> Result<SdkLoggerProvider> {
    let Some(exporter) = config.exporter.as_ref() else {
        return Err(Error::invalid_config("exporter", "no exporter configured"));
    };
    // Without a transport feature there is no exporter to build, so the
    // provider cannot be constructed. This block must stay cfg-gated along
    // with the construction below: the `log_exporter` binding only exists
    // when a transport feature is enabled.
    #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
    {
        let _ = exporter;
        return Err(Error::invalid_config(
            "exporter",
            "OTLP export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
        ));
    }
    #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
    {
        let log_exporter = crate::transport::build_log_exporter(exporter)?;
        Ok(SdkLoggerProvider::builder()
            .with_resource(resource.clone())
            .with_batch_exporter(log_exporter)
            .build())
    }
}

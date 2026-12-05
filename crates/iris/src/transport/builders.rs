//! OTLP exporter builders: one per signal.
//!
//! The shared credential, compression, TLS, and runtime handling lives in
//! the parent module; these builders only differ in the exporter type and
//! the HTTP signal path.

#[cfg(feature = "logs")]
use opentelemetry_otlp::LogExporter;
#[cfg(feature = "metrics")]
use opentelemetry_otlp::MetricExporter;
#[cfg(feature = "traces")]
use opentelemetry_otlp::SpanExporter;
use opentelemetry_otlp::WithExportConfig;

#[cfg(feature = "otlp-grpc")]
use super::{apply_grpc_compression, apply_grpc_credentials, require_tokio_runtime};
#[cfg(any(feature = "otlp-http", feature = "otlp-json"))]
use super::{apply_http_compression, apply_http_credentials, http_endpoint};
use crate::config::{Exporter, Protocol};
use crate::error::{Error, Result};

/// Build a span exporter from exporter configuration.
///
/// The gRPC protocol additionally requires a running Tokio runtime at
/// build time (tonic spawns on it); without one the build fails with a
/// typed error instead of panicking.
///
/// The endpoint is used verbatim for gRPC, and suffixed with `/v1/traces`
/// for HTTP, because the SDK does not append the signal path itself.
///
/// Returns [`Error::InvalidConfig`] when no endpoint is configured or when
/// the configured protocol needs a transport feature that is not enabled,
/// and [`Error::ExporterBuild`] when the SDK rejects the configuration.
#[cfg(feature = "traces")]
pub(crate) fn build_span_exporter(config: &Exporter) -> Result<SpanExporter> {
    let Some(endpoint) = config.endpoint.as_deref() else {
        return Err(Error::invalid_config("exporter.endpoint", "no endpoint configured"));
    };

    match config.protocol {
        Protocol::HttpProtobuf => {
            #[cfg(feature = "otlp-http")]
            {
                let builder = SpanExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "traces"))
                    .with_timeout(config.timeout);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-http"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+protobuf requires the 'otlp-http' cargo feature",
                ))
            }
        }
        Protocol::HttpJson => {
            #[cfg(feature = "otlp-json")]
            {
                let builder = SpanExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "traces"))
                    .with_timeout(config.timeout)
                    .with_protocol(opentelemetry_otlp::Protocol::HttpJson);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-json"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+JSON requires the 'otlp-json' cargo feature",
                ))
            }
        }
        Protocol::Grpc => {
            #[cfg(feature = "otlp-grpc")]
            {
                use opentelemetry_otlp::WithTonicConfig;

                require_tokio_runtime()?;
                let builder = SpanExporter::builder()
                    .with_tonic()
                    .with_endpoint(endpoint)
                    .with_timeout(config.timeout);
                let builder = if endpoint.starts_with("https://") {
                    builder.with_tls_config(
                        tonic::transport::ClientTlsConfig::new().with_webpki_roots(),
                    )
                } else {
                    builder
                };
                let builder = apply_grpc_credentials(builder, &config.credentials);
                let builder = apply_grpc_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-grpc"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/gRPC requires the 'otlp-grpc' cargo feature",
                ))
            }
        }
    }
}

/// Build a log exporter from exporter configuration.
///
/// See [`build_span_exporter`] for the endpoint, protocol, and error rules;
/// the HTTP signal path here is `/v1/logs`.
#[cfg(feature = "logs")]
pub(crate) fn build_log_exporter(config: &Exporter) -> Result<LogExporter> {
    let Some(endpoint) = config.endpoint.as_deref() else {
        return Err(Error::invalid_config("exporter.endpoint", "no endpoint configured"));
    };

    match config.protocol {
        Protocol::HttpProtobuf => {
            #[cfg(feature = "otlp-http")]
            {
                let builder = LogExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "logs"))
                    .with_timeout(config.timeout);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-http"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+protobuf requires the 'otlp-http' cargo feature",
                ))
            }
        }
        Protocol::HttpJson => {
            #[cfg(feature = "otlp-json")]
            {
                let builder = LogExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "logs"))
                    .with_timeout(config.timeout)
                    .with_protocol(opentelemetry_otlp::Protocol::HttpJson);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-json"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+JSON requires the 'otlp-json' cargo feature",
                ))
            }
        }
        Protocol::Grpc => {
            #[cfg(feature = "otlp-grpc")]
            {
                use opentelemetry_otlp::WithTonicConfig;

                require_tokio_runtime()?;
                let builder = LogExporter::builder()
                    .with_tonic()
                    .with_endpoint(endpoint)
                    .with_timeout(config.timeout);
                let builder = if endpoint.starts_with("https://") {
                    builder.with_tls_config(
                        tonic::transport::ClientTlsConfig::new().with_webpki_roots(),
                    )
                } else {
                    builder
                };
                let builder = apply_grpc_credentials(builder, &config.credentials);
                let builder = apply_grpc_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-grpc"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/gRPC requires the 'otlp-grpc' cargo feature",
                ))
            }
        }
    }
}

/// Build a metric exporter from exporter configuration.
///
/// See [`build_span_exporter`] for the endpoint, protocol, and error rules;
/// the HTTP signal path here is `/v1/metrics`.
#[cfg(feature = "metrics")]
pub(crate) fn build_metric_exporter(config: &Exporter) -> Result<MetricExporter> {
    let Some(endpoint) = config.endpoint.as_deref() else {
        return Err(Error::invalid_config("exporter.endpoint", "no endpoint configured"));
    };

    match config.protocol {
        Protocol::HttpProtobuf => {
            #[cfg(feature = "otlp-http")]
            {
                let builder = MetricExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "metrics"))
                    .with_timeout(config.timeout);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-http"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+protobuf requires the 'otlp-http' cargo feature",
                ))
            }
        }
        Protocol::HttpJson => {
            #[cfg(feature = "otlp-json")]
            {
                let builder = MetricExporter::builder()
                    .with_http()
                    .with_endpoint(http_endpoint(endpoint, "metrics"))
                    .with_timeout(config.timeout)
                    .with_protocol(opentelemetry_otlp::Protocol::HttpJson);
                let builder = apply_http_credentials(builder, &config.credentials);
                let builder = apply_http_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-json"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/HTTP+JSON requires the 'otlp-json' cargo feature",
                ))
            }
        }
        Protocol::Grpc => {
            #[cfg(feature = "otlp-grpc")]
            {
                use opentelemetry_otlp::WithTonicConfig;

                require_tokio_runtime()?;
                let builder = MetricExporter::builder()
                    .with_tonic()
                    .with_endpoint(endpoint)
                    .with_timeout(config.timeout);
                let builder = if endpoint.starts_with("https://") {
                    builder.with_tls_config(
                        tonic::transport::ClientTlsConfig::new().with_webpki_roots(),
                    )
                } else {
                    builder
                };
                let builder = apply_grpc_credentials(builder, &config.credentials);
                let builder = apply_grpc_compression(builder, config.compression);
                builder.build().map_err(|e| Error::exporter_build(e.to_string()))
            }
            #[cfg(not(feature = "otlp-grpc"))]
            {
                Err(Error::invalid_config(
                    "exporter.protocol",
                    "OTLP/gRPC requires the 'otlp-grpc' cargo feature",
                ))
            }
        }
    }
}

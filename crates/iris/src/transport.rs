//! OTLP exporter construction.
//!
//! All span, log, and metric exporters are built here with shared
//! credential and TLS handling, so the per-signal modules never duplicate
//! the protocol and authentication logic.
//!
//! This module is only compiled when at least one transport feature is
//! enabled (`otlp-http`, `otlp-grpc`, or `otlp-json`) and at least one
//! signal feature is on: it is only called from the signal modules, and
//! each exporter type only exists when its signal feature enables the
//! matching SDK feature. Without a transport there is nothing to export
//! to, and the signal modules fail fast with a typed error instead of
//! referencing this module.

#[cfg(feature = "logs")]
use opentelemetry_otlp::LogExporter;
#[cfg(feature = "metrics")]
use opentelemetry_otlp::MetricExporter;
#[cfg(feature = "traces")]
use opentelemetry_otlp::SpanExporter;
use opentelemetry_otlp::WithExportConfig;

use crate::config::{Credentials, Exporter, Protocol};
use crate::error::{Error, Result};

/// Build a span exporter from exporter configuration.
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

/// Append the per-signal OTLP/HTTP path to a generic endpoint.
///
/// The SDK uses the endpoint verbatim, so the `/v1/<signal>` suffix must be
/// added here. A trailing slash on the endpoint is removed first, so the
/// result never contains a double slash.
#[cfg(any(feature = "otlp-http", feature = "otlp-json"))]
fn http_endpoint(endpoint: &str, signal: &str) -> String {
    format!("{}/v1/{signal}", endpoint.trim_end_matches('/'))
}

/// Apply credentials to an OTLP/HTTP exporter builder as headers.
///
/// Header values are never logged; they are only placed on the request.
#[cfg(any(feature = "otlp-http", feature = "otlp-json"))]
fn apply_http_credentials<T>(builder: T, credentials: &Credentials) -> T
where
    T: opentelemetry_otlp::WithHttpConfig,
{
    use std::collections::HashMap;

    match credentials {
        Credentials::None => builder,
        Credentials::Bearer(token) => {
            let mut headers = HashMap::new();
            headers.insert("authorization".to_string(), format!("Bearer {token}"));
            builder.with_headers(headers)
        }
        Credentials::Basic { username, password } => {
            let mut headers = HashMap::new();
            let encoded = data_encoding::BASE64.encode(format!("{username}:{password}").as_bytes());
            headers.insert("authorization".to_string(), format!("Basic {encoded}"));
            builder.with_headers(headers)
        }
        Credentials::Headers(headers) => builder.with_headers(headers.clone()),
    }
}

/// Apply credentials to an OTLP/gRPC exporter builder as metadata.
///
/// Pairs whose key or value fail to parse as gRPC metadata are skipped, so
/// one bad header cannot fail exporter setup. Header values are never
/// logged; they are only placed on the request.
#[cfg(feature = "otlp-grpc")]
fn apply_grpc_credentials<T>(builder: T, credentials: &Credentials) -> T
where
    T: opentelemetry_otlp::WithTonicConfig,
{
    use tonic::metadata::{Ascii, MetadataKey, MetadataMap, MetadataValue};

    match credentials {
        Credentials::None => builder,
        Credentials::Bearer(token) => {
            let mut metadata = MetadataMap::new();
            if let Ok(value) = format!("Bearer {token}").parse::<MetadataValue<Ascii>>() {
                metadata.insert("authorization", value);
            }
            builder.with_metadata(metadata)
        }
        Credentials::Basic { username, password } => {
            let mut metadata = MetadataMap::new();
            let encoded = data_encoding::BASE64.encode(format!("{username}:{password}").as_bytes());
            if let Ok(value) = format!("Basic {encoded}").parse::<MetadataValue<Ascii>>() {
                metadata.insert("authorization", value);
            }
            builder.with_metadata(metadata)
        }
        Credentials::Headers(headers) => {
            let mut metadata = MetadataMap::new();
            for (name, value) in headers {
                if let (Ok(key), Ok(parsed)) =
                    (name.parse::<MetadataKey<Ascii>>(), value.parse::<MetadataValue<Ascii>>())
                {
                    metadata.insert(key, parsed);
                }
            }
            builder.with_metadata(metadata)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Exporter;

    /// Build an exporter config pointed at a local collector.
    #[cfg(feature = "otlp-http")]
    fn exporter_with_endpoint() -> Exporter {
        Exporter::builder().endpoint("http://localhost:4318").build()
    }

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "traces"))]
    fn span_exporter_builds_without_connecting() {
        let _exporter = build_span_exporter(&exporter_with_endpoint())
            .expect("building a span exporter must succeed");
    }

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "logs"))]
    fn log_exporter_builds_without_connecting() {
        let _exporter = build_log_exporter(&exporter_with_endpoint())
            .expect("building a log exporter must succeed");
    }

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "metrics"))]
    fn metric_exporter_builds_without_connecting() {
        let _exporter = build_metric_exporter(&exporter_with_endpoint())
            .expect("building a metric exporter must succeed");
    }

    #[test]
    #[cfg(feature = "traces")]
    fn span_exporter_without_endpoint_is_an_error() {
        let config = Exporter::builder().build();
        assert!(build_span_exporter(&config).is_err());
    }

    #[test]
    #[cfg(feature = "logs")]
    fn log_exporter_without_endpoint_is_an_error() {
        let config = Exporter::builder().build();
        assert!(build_log_exporter(&config).is_err());
    }

    #[test]
    #[cfg(feature = "metrics")]
    fn metric_exporter_without_endpoint_is_an_error() {
        let config = Exporter::builder().build();
        assert!(build_metric_exporter(&config).is_err());
    }
}

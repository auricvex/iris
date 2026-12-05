//! OTLP exporter construction.
//!
//! All span, log, and metric exporters are built here with shared
//! credential and TLS handling, so the per-signal modules never duplicate
//! the protocol and authentication logic. The per-signal builders live in
//! [`builders`]; this module holds the shared helpers and the tests.
//!
//! This module is only compiled when at least one transport feature is
//! enabled (`otlp-http`, `otlp-grpc`, or `otlp-json`) and at least one
//! signal feature is on: it is only called from the signal modules, and
//! each exporter type only exists when its signal feature enables the
//! matching SDK feature. Without a transport there is nothing to export
//! to, and the signal modules fail fast with a typed error instead of
//! referencing this module.

mod builders;

#[cfg(feature = "logs")]
pub(crate) use builders::build_log_exporter;
#[cfg(feature = "metrics")]
pub(crate) use builders::build_metric_exporter;
#[cfg(feature = "traces")]
pub(crate) use builders::build_span_exporter;

use crate::config::{Compression, Credentials};
use crate::error::{Error, Result};

/// Require a running Tokio runtime before building a gRPC exporter.
///
/// tonic's channel spawns on a Tokio runtime at build time, so building
/// one without a runtime panics inside hyper-util. Return a typed error
/// naming the protocol instead, so `init()` never panics on this.
#[cfg(feature = "otlp-grpc")]
fn require_tokio_runtime() -> Result<()> {
    if tokio::runtime::Handle::try_current().is_err() {
        return Err(Error::invalid_config(
            "exporter.protocol",
            "OTLP/gRPC requires a running Tokio runtime; call init() from within a Tokio runtime (for example under #[tokio::main]) or use HTTP+protobuf/JSON",
        ));
    }
    Ok(())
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

/// Apply compression to an OTLP/HTTP exporter builder.
///
/// `None` and `Compression::None` both mean "no compression".
#[cfg(any(feature = "otlp-http", feature = "otlp-json"))]
fn apply_http_compression<T>(builder: T, compression: Option<Compression>) -> T
where
    T: opentelemetry_otlp::WithHttpConfig,
{
    match compression {
        Some(Compression::Gzip) => builder.with_compression(opentelemetry_otlp::Compression::Gzip),
        Some(Compression::None) | None => builder,
    }
}

/// Apply compression to an OTLP/gRPC exporter builder.
///
/// `None` and `Compression::None` both mean "no compression".
#[cfg(feature = "otlp-grpc")]
fn apply_grpc_compression<T>(builder: T, compression: Option<Compression>) -> T
where
    T: opentelemetry_otlp::WithTonicConfig,
{
    match compression {
        Some(Compression::Gzip) => builder.with_compression(opentelemetry_otlp::Compression::Gzip),
        Some(Compression::None) | None => builder,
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
    use crate::config::{Exporter, Protocol};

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

    /// Build an exporter config with gzip compression pointed at a local collector.
    #[cfg(any(feature = "otlp-http", feature = "otlp-json", feature = "otlp-grpc"))]
    fn exporter_with_gzip(protocol: Protocol) -> Exporter {
        Exporter::builder()
            .endpoint("http://localhost:4318")
            .protocol(protocol)
            .compression(Compression::Gzip)
            .build()
    }

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "traces"))]
    fn span_exporter_builds_with_gzip_http() {
        let _exporter = build_span_exporter(&exporter_with_gzip(Protocol::HttpProtobuf))
            .expect("gzip over HTTP+protobuf must build");
    }

    #[test]
    #[cfg(all(feature = "otlp-json", feature = "traces"))]
    fn span_exporter_builds_with_gzip_json() {
        let _exporter = build_span_exporter(&exporter_with_gzip(Protocol::HttpJson))
            .expect("gzip over HTTP+JSON must build");
    }

    /// Enter a Tokio runtime for a gRPC exporter build (tonic needs one).
    #[cfg(all(feature = "otlp-grpc", feature = "traces"))]
    fn enter_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a test runtime builds")
    }

    #[test]
    #[cfg(all(feature = "otlp-grpc", feature = "traces"))]
    fn span_exporter_builds_with_grpc_plain() {
        let runtime = enter_runtime();
        let _guard = runtime.enter();
        let config =
            Exporter::builder().endpoint("http://localhost:4318").protocol(Protocol::Grpc).build();
        let _exporter = build_span_exporter(&config).expect("plain gRPC must build");
    }

    #[test]
    #[cfg(all(feature = "otlp-grpc", feature = "traces"))]
    fn span_exporter_grpc_without_runtime_is_an_error() {
        // No runtime is entered on this test thread, so the build must
        // fail with a typed error, not panic inside tonic/hyper-util.
        let config =
            Exporter::builder().endpoint("http://localhost:4318").protocol(Protocol::Grpc).build();
        let err = build_span_exporter(&config).unwrap_err();
        assert!(
            matches!(err, Error::InvalidConfig { variable, .. } if variable == "exporter.protocol"),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    #[cfg(all(feature = "otlp-grpc", feature = "traces"))]
    fn span_exporter_builds_with_gzip_grpc() {
        let runtime = enter_runtime();
        let _guard = runtime.enter();
        let _exporter = build_span_exporter(&exporter_with_gzip(Protocol::Grpc))
            .expect("gzip over gRPC must build");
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

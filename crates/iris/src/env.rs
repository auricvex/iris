//! Standard `OTel` environment variable parsing.
//!
//! Reads the following variables (all optional, builder values take
//! precedence):
//!
//! | Variable | Maps to |
//! |---|
//! | `OTEL_SERVICE_NAME` | service name |
//! | `OTEL_EXPORTER_OTLP_ENDPOINT` | collector endpoint |
//! | `OTEL_EXPORTER_OTLP_PROTOCOL` | `grpc`, `http/protobuf`, or `http/json` |
//! | `OTEL_EXPORTER_OTLP_HEADERS` | comma-separated `key=value` pairs |
//! | `OTEL_EXPORTER_OTLP_TIMEOUT` | export timeout in milliseconds |
//! | `OTEL_TRACES_SAMPLER` | sampling strategy name |
//! | `OTEL_TRACES_SAMPLER_ARG` | sampler argument (e.g., ratio) |
//!
//! Parsing is strict: a set variable with a value that cannot be parsed
//! fails with [`Error::InvalidConfig`] naming the variable, instead of
//! being silently ignored. The one exception is `OTEL_EXPORTER_OTLP_HEADERS`,
//! where malformed `key=value` pairs are skipped and the rest are kept.

use std::collections::HashMap;
use std::time::Duration;

use crate::config::{ParentBased, Protocol, Sampling};
use crate::error::Error;

/// Parsed `OTel` environment variables (all optional).
#[derive(Debug, Default)]
pub(crate) struct EnvConfig {
    /// Service name from `OTEL_SERVICE_NAME`.
    pub service_name: Option<String>,
    /// Collector endpoint from `OTEL_EXPORTER_OTLP_ENDPOINT`.
    pub endpoint: Option<String>,
    /// OTLP protocol from `OTEL_EXPORTER_OTLP_PROTOCOL`.
    pub protocol: Option<Protocol>,
    /// Export headers from `OTEL_EXPORTER_OTLP_HEADERS`.
    pub headers: Option<HashMap<String, String>>,
    /// Export timeout from `OTEL_EXPORTER_OTLP_TIMEOUT` (milliseconds).
    pub timeout: Option<Duration>,
    /// Sampling strategy from `OTEL_TRACES_SAMPLER` (+ `_ARG`).
    pub sampler: Option<Sampling>,
}

/// Read standard `OTel` environment variables.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming the variable when a set value
/// cannot be parsed.
pub(crate) fn read_env() -> Result<EnvConfig, Error> {
    let protocol = match std::env::var("OTEL_EXPORTER_OTLP_PROTOCOL") {
        Ok(raw) => Some(
            raw.parse::<Protocol>()
                .map_err(|reason| Error::invalid_config("OTEL_EXPORTER_OTLP_PROTOCOL", reason))?,
        ),
        Err(_) => None,
    };
    let timeout = match std::env::var("OTEL_EXPORTER_OTLP_TIMEOUT") {
        Ok(raw) => Some(raw.parse::<u64>().map(Duration::from_millis).map_err(|_| {
            Error::invalid_config(
                "OTEL_EXPORTER_OTLP_TIMEOUT",
                "expected an integer number of milliseconds",
            )
        })?),
        Err(_) => None,
    };
    let sampler = match std::env::var("OTEL_TRACES_SAMPLER") {
        Ok(raw) => {
            let arg = std::env::var("OTEL_TRACES_SAMPLER_ARG").ok();
            parse_sampler_value(&raw, arg.as_deref())?
        }
        Err(_) => None,
    };
    let headers = std::env::var("OTEL_EXPORTER_OTLP_HEADERS")
        .ok()
        .map(|raw| parse_headers_value(&raw))
        .filter(|headers| !headers.is_empty());

    Ok(EnvConfig {
        service_name: std::env::var("OTEL_SERVICE_NAME").ok(),
        endpoint: std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok(),
        protocol,
        headers,
        timeout,
        sampler,
    })
}

/// Parse a sampler name (`OTEL_TRACES_SAMPLER`) with its optional argument
/// (`OTEL_TRACES_SAMPLER_ARG`).
///
/// Returns `Ok(None)` for an empty name, so a set-but-empty variable
/// behaves as unset.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `OTEL_TRACES_SAMPLER` for an
/// unknown sampler name, or `OTEL_TRACES_SAMPLER_ARG` for a ratio argument
/// that is not a number.
pub(crate) fn parse_sampler_value(
    name: &str,
    arg: Option<&str>,
) -> Result<Option<Sampling>, Error> {
    let ratio = |arg: Option<&str>| -> Result<f64, Error> {
        match arg {
            None => Ok(1.0),
            Some(raw) => raw.trim().parse::<f64>().map_err(|_| {
                Error::invalid_config(
                    "OTEL_TRACES_SAMPLER_ARG",
                    "expected a number between 0.0 and 1.0",
                )
            }),
        }
    };
    match name.to_lowercase().as_str() {
        "" => Ok(None),
        "always_on" => Ok(Some(Sampling::AlwaysOn)),
        "always_off" => Ok(Some(Sampling::AlwaysOff)),
        "traceidratio" => Ok(Some(Sampling::trace_id_ratio(ratio(arg)?))),
        "parentbased_always_on" | "parentbased" => {
            Ok(Some(Sampling::ParentBased(ParentBased::default())))
        }
        "parentbased_traceidratio" => {
            Ok(Some(Sampling::ParentBased(ParentBased::new(Sampling::trace_id_ratio(ratio(arg)?)))))
        }
        _ => Err(Error::invalid_config("OTEL_TRACES_SAMPLER", format!("unknown sampler: {name}"))),
    }
}

/// Parse `OTEL_EXPORTER_OTLP_HEADERS` as comma-separated `key=value` pairs.
///
/// Malformed pairs (no `=`) are skipped; keys and values are trimmed.
pub(crate) fn parse_headers_value(raw: &str) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    for pair in raw.split(',') {
        if let Some((key, value)) = pair.split_once('=') {
            headers.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_env_returns_a_config() {
        // The process environment may or may not define OTEL_* variables;
        // either way the call must not panic.
        let _ = read_env();
    }

    #[test]
    fn parse_headers_value_splits_pairs() {
        let headers = parse_headers_value("x-api-key=abc, x-team = eng ");
        assert_eq!(headers.get("x-api-key").map(String::as_str), Some("abc"));
        assert_eq!(headers.get("x-team").map(String::as_str), Some("eng"));
    }

    #[test]
    fn parse_headers_value_skips_malformed_pairs() {
        let headers = parse_headers_value("good=yes,broken,also-good=no");
        assert_eq!(headers.len(), 2);
        assert_eq!(headers.get("good").map(String::as_str), Some("yes"));
        assert_eq!(headers.get("also-good").map(String::as_str), Some("no"));
    }

    #[test]
    fn parse_headers_value_empty_is_empty() {
        assert!(parse_headers_value("").is_empty());
    }

    #[test]
    fn parse_sampler_value_always() {
        assert_eq!(parse_sampler_value("always_on", None).unwrap(), Some(Sampling::AlwaysOn));
        assert_eq!(parse_sampler_value("ALWAYS_OFF", None).unwrap(), Some(Sampling::AlwaysOff));
    }

    #[test]
    fn parse_sampler_value_trace_id_ratio() {
        assert_eq!(
            parse_sampler_value("traceidratio", Some("0.25")).unwrap(),
            Some(Sampling::TraceIdRatio(0.25))
        );
        // No argument defaults to sampling everything.
        assert_eq!(
            parse_sampler_value("traceidratio", None).unwrap(),
            Some(Sampling::TraceIdRatio(1.0))
        );
    }

    #[test]
    fn parse_sampler_value_parent_based() {
        assert_eq!(
            parse_sampler_value("parentbased_always_on", None).unwrap(),
            Some(Sampling::ParentBased(ParentBased::default()))
        );
        let expected = ParentBased::new(Sampling::TraceIdRatio(0.5));
        assert_eq!(
            parse_sampler_value("parentbased_traceidratio", Some("0.5")).unwrap(),
            Some(Sampling::ParentBased(expected))
        );
    }

    #[test]
    fn parse_sampler_value_rejects_unknown_sampler() {
        let err = parse_sampler_value("sometimes", None).unwrap_err();
        assert!(
            matches!(err, Error::InvalidConfig { variable, .. } if variable == "OTEL_TRACES_SAMPLER")
        );
    }

    #[test]
    fn parse_sampler_value_rejects_bad_ratio() {
        let err = parse_sampler_value("traceidratio", Some("all")).unwrap_err();
        assert!(
            matches!(err, Error::InvalidConfig { variable, .. } if variable == "OTEL_TRACES_SAMPLER_ARG")
        );
    }
}

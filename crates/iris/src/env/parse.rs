//! Pure parsers for individual `OTel` environment variable values.
//!
//! Every parser here is a pure function of its input string, so unit
//! tests exercise them without touching the process environment. A set
//! variable with an unparseable value fails with
//! [`Error::InvalidConfig`] naming the variable; an empty value behaves
//! as unset. The one lenient case is `OTEL_EXPORTER_OTLP_HEADERS` (and
//! its per-signal siblings), where malformed `key=value` pairs are
//! skipped and the rest are kept.

use std::collections::HashMap;
use std::time::Duration;

use crate::config::{Compression, ExporterKind, ParentBased, Propagator, Protocol, Sampling};
use crate::error::Error;

/// Parse a boolean (`"true"` / `"false"`, case-insensitive).
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` for any other value.
pub(crate) fn parse_bool(var: &'static str, raw: &str) -> Result<bool, Error> {
    match raw.to_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Error::invalid_config(var, "expected \"true\" or \"false\"")),
    }
}

/// Parse a millisecond count into a [`Duration`].
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` when the value is not
/// a non-negative integer number of milliseconds.
pub(crate) fn parse_millis(var: &'static str, raw: &str) -> Result<Duration, Error> {
    raw.trim()
        .parse::<u64>()
        .map(Duration::from_millis)
        .map_err(|_| Error::invalid_config(var, "expected an integer number of milliseconds"))
}

/// Parse a non-negative integer.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` when the value is not
/// a non-negative integer.
pub(crate) fn parse_usize(var: &'static str, raw: &str) -> Result<usize, Error> {
    raw.trim()
        .parse::<usize>()
        .map_err(|_| Error::invalid_config(var, "expected a non-negative integer"))
}

/// Parse a non-negative integer as `u32`.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` when the value is not
/// a non-negative integer that fits in a `u32`.
pub(crate) fn parse_u32(var: &'static str, raw: &str) -> Result<u32, Error> {
    raw.trim()
        .parse::<u32>()
        .map_err(|_| Error::invalid_config(var, "expected a non-negative integer"))
}

/// Parse a sampling ratio in `0.0..=1.0`.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` when the value is not
/// a number in range.
pub(crate) fn parse_ratio(var: &'static str, raw: &str) -> Result<f64, Error> {
    let ratio: f64 = raw
        .trim()
        .parse()
        .map_err(|_| Error::invalid_config(var, "expected a number between 0.0 and 1.0"))?;
    if ratio.is_finite() && (0.0..=1.0).contains(&ratio) {
        Ok(ratio)
    } else {
        Err(Error::invalid_config(var, "expected a number between 0.0 and 1.0"))
    }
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
/// unknown sampler name or for `jaeger_remote` (not supported), or
/// `OTEL_TRACES_SAMPLER_ARG` for a ratio argument that is not a number
/// in `0.0..=1.0`.
pub(crate) fn parse_sampler_value(
    name: &str,
    arg: Option<&str>,
) -> Result<Option<Sampling>, Error> {
    let ratio = |arg: Option<&str>| -> Result<f64, Error> {
        match arg {
            None => Ok(1.0),
            Some(raw) => parse_ratio("OTEL_TRACES_SAMPLER_ARG", raw),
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
        "parentbased_always_off" => {
            Ok(Some(Sampling::ParentBased(ParentBased::all(Sampling::AlwaysOff))))
        }
        "parentbased_traceidratio" => {
            Ok(Some(Sampling::ParentBased(ParentBased::new(Sampling::trace_id_ratio(ratio(arg)?)))))
        }
        "jaeger_remote" | "parentbased_jaeger_remote" => Err(Error::invalid_config(
            "OTEL_TRACES_SAMPLER",
            "jaeger_remote sampling is not supported; use always_on, always_off, \
             traceidratio, or a parentbased sampler instead",
        )),
        _ => Err(Error::invalid_config("OTEL_TRACES_SAMPLER", format!("unknown sampler: {name}"))),
    }
}

/// Parse `OTEL_PROPAGATORS` as a comma-separated list.
///
/// Returns `Ok(None)` for an empty value (unset). The value `none` on
/// its own means "no propagators" (`Some(vec![])`); mixed with anything
/// else it is an error.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `OTEL_PROPAGATORS` for an
/// unknown propagator name or for `none` mixed with other propagators.
pub(crate) fn parse_propagators_value(raw: &str) -> Result<Option<Vec<Propagator>>, Error> {
    let mut propagators = Vec::new();
    let mut saw_none = false;
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.eq_ignore_ascii_case("none") {
            saw_none = true;
            continue;
        }
        let propagator: Propagator =
            part.parse().map_err(|reason| Error::invalid_config("OTEL_PROPAGATORS", reason))?;
        if !propagators.contains(&propagator) {
            propagators.push(propagator);
        }
    }
    if saw_none && !propagators.is_empty() {
        return Err(Error::invalid_config(
            "OTEL_PROPAGATORS",
            "\"none\" cannot be combined with other propagators",
        ));
    }
    if saw_none {
        return Ok(Some(Vec::new()));
    }
    if propagators.is_empty() {
        return Ok(None);
    }
    Ok(Some(propagators))
}

/// Parse a per-signal exporter selection (`OTEL_TRACES_EXPORTER`,
/// `OTEL_METRICS_EXPORTER`, `OTEL_LOGS_EXPORTER`).
///
/// `prometheus` is only valid for metrics; for traces and logs it is an
/// error naming the variable.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` for an unknown value
/// or for `prometheus` on a signal that does not support it.
pub(crate) fn parse_exporter_kind(
    var: &'static str,
    raw: &str,
    allow_prometheus: bool,
) -> Result<ExporterKind, Error> {
    let kind: ExporterKind = raw.parse().map_err(|reason| Error::invalid_config(var, reason))?;
    if kind == ExporterKind::Prometheus && !allow_prometheus {
        return Err(Error::invalid_config(
            var,
            "prometheus is only valid for OTEL_METRICS_EXPORTER",
        ));
    }
    Ok(kind)
}

/// Parse an OTLP compression value (`OTEL_EXPORTER_OTLP_COMPRESSION` and
/// its per-signal siblings).
///
/// Returns `Ok(None)` for `"none"` (no compression) and for an empty
/// value (unset).
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` for a value other than
/// `gzip` or `none`.
pub(crate) fn parse_compression_value(
    var: &'static str,
    raw: &str,
) -> Result<Option<Compression>, Error> {
    match raw.to_lowercase().as_str() {
        "" | "none" => Ok(None),
        "gzip" => Ok(Some(Compression::Gzip)),
        _ => Err(Error::invalid_config(
            var,
            format!("unknown compression: {raw} (expected \"gzip\" or \"none\")"),
        )),
    }
}

/// Parse an OTLP protocol value (`OTEL_EXPORTER_OTLP_PROTOCOL` and its
/// per-signal siblings).
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming `var` for an unknown protocol.
pub(crate) fn parse_protocol_value(var: &'static str, raw: &str) -> Result<Protocol, Error> {
    raw.parse().map_err(|reason| Error::invalid_config(var, reason))
}

/// Parse `OTEL_EXPORTER_OTLP_HEADERS` (and per-signal siblings) as
/// comma-separated `key=value` pairs.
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

/// Parse `OTEL_RESOURCE_ATTRIBUTES` as comma-separated `key=value` pairs.
///
/// Keys are trimmed; values keep their text after the first `=`, so a
/// value may itself contain `=`. An empty value behaves as unset.
///
/// # Errors
///
/// Returns [`Error::InvalidConfig`] naming
/// `OTEL_RESOURCE_ATTRIBUTES` for a pair without `=` or with an empty key.
pub(crate) fn parse_resource_attributes(raw: &str) -> Result<Vec<(String, String)>, Error> {
    const VAR: &str = "OTEL_RESOURCE_ATTRIBUTES";
    let mut attributes = Vec::new();
    for pair in raw.split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((key, value)) = pair.split_once('=') else {
            return Err(Error::invalid_config(
                VAR,
                format!("expected key=value pairs, found {pair:?}"),
            ));
        };
        let key = key.trim();
        if key.is_empty() {
            return Err(Error::invalid_config(VAR, "resource attribute key must not be empty"));
        }
        attributes.push((key.to_string(), value.trim().to_string()));
    }
    Ok(attributes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bool_accepts_true_and_false() {
        assert!(parse_bool("OTEL_SDK_DISABLED", "true").unwrap());
        assert!(!parse_bool("OTEL_SDK_DISABLED", "FALSE").unwrap());
        assert!(parse_bool("OTEL_SDK_DISABLED", "maybe").is_err());
        let err = parse_bool("OTEL_SDK_DISABLED", "maybe").unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
            if variable == "OTEL_SDK_DISABLED"));
    }

    #[test]
    fn parse_millis_and_integers() {
        assert_eq!(parse_millis("X", "5000").unwrap(), Duration::from_millis(5000));
        assert!(parse_millis("X", "1.5").is_err());
        assert_eq!(parse_usize("X", "2048").unwrap(), 2048);
        assert!(parse_usize("X", "-1").is_err());
        assert_eq!(parse_u32("X", "128").unwrap(), 128);
        assert!(parse_u32("X", "4294967296").is_err());
    }

    #[test]
    fn parse_ratio_rejects_out_of_range() {
        assert_eq!(parse_ratio("OTEL_TRACES_SAMPLER_ARG", "0.25").unwrap(), 0.25);
        assert!(parse_ratio("OTEL_TRACES_SAMPLER_ARG", "1.5").is_err());
        assert!(parse_ratio("OTEL_TRACES_SAMPLER_ARG", "all").is_err());
    }

    #[test]
    fn parse_headers_value_splits_pairs() {
        let headers = parse_headers_value("x-api-key=abc,x-team=eng");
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
    fn parse_resource_attributes_splits_pairs() {
        let attrs =
            parse_resource_attributes("service.name=svc,deployment.environment.name=prod,k=v=w")
                .unwrap();
        assert_eq!(attrs.len(), 3);
        assert_eq!(attrs[0], ("service.name".to_string(), "svc".to_string()));
        assert_eq!(attrs[2], ("k".to_string(), "v=w".to_string()));
    }

    #[test]
    fn parse_resource_attributes_rejects_malformed() {
        let err = parse_resource_attributes("good=yes,broken").unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
            if variable == "OTEL_RESOURCE_ATTRIBUTES"));
        assert!(parse_resource_attributes("=value").is_err());
        assert_eq!(parse_resource_attributes("").unwrap(), []);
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
        // Out-of-range ratios are rejected, naming the argument variable.
        let err = parse_sampler_value("traceidratio", Some("1.5")).unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
            if variable == "OTEL_TRACES_SAMPLER_ARG"));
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
        assert_eq!(
            parse_sampler_value("parentbased_always_off", None).unwrap(),
            Some(Sampling::ParentBased(ParentBased::all(Sampling::AlwaysOff)))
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

    #[test]
    fn parse_sampler_value_rejects_jaeger_remote() {
        for name in ["jaeger_remote", "parentbased_jaeger_remote"] {
            let err = parse_sampler_value(name, None).unwrap_err();
            assert!(
                matches!(err, Error::InvalidConfig { variable, .. } if variable == "OTEL_TRACES_SAMPLER"),
                "{name} must fail naming OTEL_TRACES_SAMPLER"
            );
        }
    }

    #[test]
    fn parse_propagators_value_lists() {
        assert_eq!(
            parse_propagators_value("tracecontext,baggage").unwrap(),
            Some(vec![Propagator::TraceContext, Propagator::Baggage])
        );
        assert_eq!(
            parse_propagators_value("b3, jaeger, xray").unwrap(),
            Some(vec![Propagator::B3, Propagator::Jaeger, Propagator::XRay])
        );
        assert_eq!(parse_propagators_value("none").unwrap(), Some(Vec::new()));
        assert_eq!(parse_propagators_value("").unwrap(), None);
        // Duplicates collapse, order is kept.
        assert_eq!(
            parse_propagators_value("baggage,tracecontext,baggage").unwrap(),
            Some(vec![Propagator::Baggage, Propagator::TraceContext])
        );
    }

    #[test]
    fn parse_propagators_value_rejects_unknown_and_mixed_none() {
        let err = parse_propagators_value("tracecontext,datadog").unwrap_err();
        assert!(
            matches!(err, Error::InvalidConfig { variable, .. } if variable == "OTEL_PROPAGATORS")
        );
        let err = parse_propagators_value("none,tracecontext").unwrap_err();
        assert!(
            matches!(err, Error::InvalidConfig { variable, .. } if variable == "OTEL_PROPAGATORS")
        );
    }

    #[test]
    fn parse_exporter_kind_values() {
        assert_eq!(
            parse_exporter_kind("OTEL_METRICS_EXPORTER", "prometheus", true).unwrap(),
            ExporterKind::Prometheus
        );
        assert!(parse_exporter_kind("OTEL_TRACES_EXPORTER", "prometheus", false).is_err());
        assert_eq!(
            parse_exporter_kind("OTEL_TRACES_EXPORTER", "none", false).unwrap(),
            ExporterKind::Disabled
        );
        assert!(parse_exporter_kind("OTEL_TRACES_EXPORTER", "datadog", false).is_err());
    }

    #[test]
    fn parse_compression_value_values() {
        assert_eq!(
            parse_compression_value("OTEL_EXPORTER_OTLP_COMPRESSION", "gzip").unwrap(),
            Some(Compression::Gzip)
        );
        assert_eq!(
            parse_compression_value("OTEL_EXPORTER_OTLP_COMPRESSION", "none").unwrap(),
            None
        );
        assert_eq!(parse_compression_value("OTEL_EXPORTER_OTLP_COMPRESSION", "").unwrap(), None);
        assert!(parse_compression_value("OTEL_EXPORTER_OTLP_COMPRESSION", "zstd").is_err());
    }

    #[test]
    fn parse_protocol_value_values() {
        assert_eq!(
            parse_protocol_value("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc").unwrap(),
            Protocol::Grpc
        );
        assert!(parse_protocol_value("OTEL_EXPORTER_OTLP_PROTOCOL", "thrift").is_err());
    }
}

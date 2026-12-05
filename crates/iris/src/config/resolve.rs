//! Env-to-config resolution helpers for [`ConfigBuilder`](super::ConfigBuilder).
//!
//! These turn a parsed [`EnvConfig`](crate::env::EnvConfig) into the
//! effective per-signal configuration when the builder left a signal
//! unset. They live apart from the builder so `builder.rs` stays under
//! the 350-line file limit.

use super::{Credentials, Exporter, ExporterKind, LogsConfig, MetricsConfig, TracingConfig};
use crate::env::{EnvConfig, SignalEnv};

/// Remove one `key` from a resource-attribute list, returning its value.
pub(crate) fn take_attr(attrs: &mut Vec<(String, String)>, key: &str) -> Option<String> {
    attrs.iter().position(|(k, _)| k == key).map(|index| attrs.remove(index).1)
}

/// Build a global exporter from generic env vars, if any are set.
pub(crate) fn exporter_from_env(env: &EnvConfig) -> Option<Exporter> {
    if env.endpoint.is_none()
        && env.protocol.is_none()
        && env.timeout.is_none()
        && env.headers.is_none()
        && env.compression.is_none()
    {
        return None;
    }
    let mut exporter = Exporter::default();
    if let Some(endpoint) = &env.endpoint {
        exporter.endpoint = Some(endpoint.clone());
    }
    if let Some(protocol) = env.protocol {
        exporter.protocol = protocol;
    }
    if let Some(timeout) = env.timeout {
        exporter.timeout = timeout;
    }
    if let Some(headers) = &env.headers {
        exporter.credentials = Credentials::Headers(headers.clone());
    }
    if let Some(compression) = env.compression {
        exporter.compression = Some(compression);
    }
    Some(exporter)
}

/// Resolve tracing from env when the builder left it unset.
pub(crate) fn tracing_from_env(
    env: &EnvConfig,
    exporter: Option<&Exporter>,
) -> Option<TracingConfig> {
    if env.sdk_disabled || env.traces_kind == Some(ExporterKind::Disabled) {
        return None;
    }
    Some(TracingConfig {
        sampling: env.sampler.clone().unwrap_or_default(),
        exporter_kind: env.traces_kind,
        batch: env.traces_batch,
        span_limits: env.span_limits,
        exporter: resolve_signal_exporter(exporter, &env.traces),
        ..Default::default()
    })
}

/// Resolve logs from env when the builder left them unset.
pub(crate) fn logs_from_env(env: &EnvConfig, exporter: Option<&Exporter>) -> Option<LogsConfig> {
    if env.sdk_disabled || env.logs_kind == Some(ExporterKind::Disabled) {
        return None;
    }
    Some(LogsConfig {
        exporter_kind: env.logs_kind,
        batch: env.logs_batch,
        exporter: resolve_signal_exporter(exporter, &env.logs),
    })
}

/// Resolve metrics from env when the builder left them unset.
pub(crate) fn metrics_from_env(
    env: &EnvConfig,
    exporter: Option<&Exporter>,
) -> Option<MetricsConfig> {
    if env.sdk_disabled || env.metrics_kind == Some(ExporterKind::Disabled) {
        return None;
    }
    Some(MetricsConfig {
        export_interval: env.metric_export_interval,
        exporter_kind: env.metrics_kind,
        exporter: resolve_signal_exporter(exporter, &env.metrics),
        ..Default::default()
    })
}

/// Resolve the effective exporter for one signal: the global exporter
/// (builder or generic env vars) with per-signal env vars applied on
/// top. Returns `None` when neither the global exporter nor any
/// per-signal value is set.
fn resolve_signal_exporter(global: Option<&Exporter>, signal: &SignalEnv) -> Option<Exporter> {
    let has_signal = signal.endpoint.is_some()
        || signal.headers.is_some()
        || signal.protocol.is_some()
        || signal.timeout.is_some()
        || signal.compression.is_some();
    if global.is_none() && !has_signal {
        return None;
    }
    let mut exporter = global.cloned().unwrap_or_default();
    if let Some(endpoint) = &signal.endpoint {
        exporter.endpoint = Some(endpoint.clone());
    }
    if let Some(headers) = &signal.headers {
        exporter.credentials = Credentials::Headers(headers.clone());
    }
    if let Some(protocol) = signal.protocol {
        exporter.protocol = protocol;
    }
    if let Some(timeout) = signal.timeout {
        exporter.timeout = timeout;
    }
    if let Some(compression) = signal.compression {
        exporter.compression = Some(compression);
    }
    Some(exporter)
}

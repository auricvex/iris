//! Builder for [`Config`].

use super::resolve::{
    exporter_from_env, logs_from_env, metrics_from_env, take_attr, tracing_from_env,
};
use super::{
    Config, Exporter, FileAppenderConfig, Format, Level, LogsConfig, MetricsConfig,
    PrometheusConfig, Propagator, TracingConfig,
};
use crate::env::EnvConfig;

/// Builder for [`Config`].
///
/// Resolution order: **builder values > env vars > hardcoded defaults**.
///
/// Standard `OTel` environment variables (`OTEL_SERVICE_NAME`,
/// `OTEL_EXPORTER_OTLP_ENDPOINT`, etc.) are read automatically and
/// applied as defaults that builder methods can override. A config file
/// loader arrives in v1.1 (S1) as `ConfigBuilder::from_file`, slotting
/// between env vars and defaults without changing [`Self::build`].
///
/// # Example
///
/// ```
/// use spectro::Config;
///
/// let _config = Config::builder()
///     .service_name("my-service")
///     .service_version("1.0.0")
///     .allow_crate("my_service")
///     .build()?;
/// # Ok::<(), spectro::Error>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct ConfigBuilder {
    service_name: Option<String>,
    service_version: Option<String>,
    environment: Option<String>,
    service_namespace: Option<String>,
    service_instance_id: Option<String>,
    exporter: Option<Exporter>,
    /// Unset = use defaults, disabled, or a custom config.
    tracing: Maybe<TracingConfig>,
    logs: Maybe<LogsConfig>,
    metrics: Maybe<MetricsConfig>,
    prometheus: Option<PrometheusConfig>,
    propagators: Option<Vec<Propagator>>,
    enable_console_output: Option<bool>,
    log_level: Option<Level>,
    output_format: Option<Format>,
    allowed_crates: Vec<String>,
    custom_filters: Vec<String>,
    custom_attributes: Vec<(String, String)>,
    /// Rolling file log appender settings; `None` = console only.
    file_appender: Option<FileAppenderConfig>,
}

/// Tri-state for an optional sub-config: unset (use defaults),
/// disabled, or set to a custom value.
#[derive(Debug, Clone, Default)]
enum Maybe<T> {
    /// Not set: fall back to environment variables, then defaults.
    #[default]
    Unset,
    /// Explicitly disabled.
    Disabled,
    /// Set to a custom value.
    Set(T),
}

impl ConfigBuilder {
    /// Create a new builder. All fields start unset and will fall back
    /// to environment variables, then hardcoded defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // ── Service identity ───────────────────────────────────────────

    /// Set the service name.
    #[must_use]
    pub fn service_name(mut self, name: impl Into<String>) -> Self {
        self.service_name = Some(name.into());
        self
    }

    /// Set the service version.
    #[must_use]
    pub fn service_version(mut self, version: impl Into<String>) -> Self {
        self.service_version = Some(version.into());
        self
    }

    /// Set the deployment environment (e.g., `"production"`, `"staging"`).
    #[must_use]
    pub fn environment(mut self, env: impl Into<String>) -> Self {
        self.environment = Some(env.into());
        self
    }

    /// Set the service namespace for grouping related services.
    #[must_use]
    pub fn namespace(mut self, ns: impl Into<String>) -> Self {
        self.service_namespace = Some(ns.into());
        self
    }

    /// Set a unique instance identifier for this service instance.
    #[must_use]
    pub fn instance_id(mut self, id: impl Into<String>) -> Self {
        self.service_instance_id = Some(id.into());
        self
    }

    // ── Sub-configs ────────────────────────────────────────────────

    /// Set the exporter configuration. Overrides any env var defaults
    /// for endpoint, protocol, timeout, and credentials.
    #[must_use]
    pub fn exporter(mut self, config: Exporter) -> Self {
        self.exporter = Some(config);
        self
    }

    /// Set the tracing configuration. Implicitly enables tracing.
    #[must_use]
    pub fn tracing(mut self, config: TracingConfig) -> Self {
        self.tracing = Maybe::Set(config);
        self
    }

    /// Disable distributed tracing.
    #[must_use]
    pub fn disable_tracing(mut self) -> Self {
        self.tracing = Maybe::Disabled;
        self
    }

    /// Set the log configuration. Implicitly enables log export.
    #[must_use]
    pub fn logs(mut self, logs: LogsConfig) -> Self {
        self.logs = Maybe::Set(logs);
        self
    }

    /// Disable OTLP log export.
    #[must_use]
    pub fn disable_logging(mut self) -> Self {
        self.logs = Maybe::Disabled;
        self
    }

    /// Set the metrics configuration. Implicitly enables metrics.
    #[must_use]
    pub fn metrics(mut self, config: MetricsConfig) -> Self {
        self.metrics = Maybe::Set(config);
        self
    }

    /// Disable metrics.
    #[must_use]
    pub fn disable_metrics(mut self) -> Self {
        self.metrics = Maybe::Disabled;
        self
    }

    /// Set the Prometheus scrape configuration: the standalone
    /// listener's address and path, and whether `init()` starts it.
    /// Only applies when the metrics exporter is Prometheus; without
    /// this call the defaults apply (listener enabled, `0.0.0.0:9464`,
    /// `/metrics`).
    #[must_use]
    pub fn prometheus(mut self, config: PrometheusConfig) -> Self {
        self.prometheus = Some(config);
        self
    }

    /// Also write JSON log lines to rolling files, with the given
    /// settings. Without this call there is no file output. The files
    /// get the same events (and the same env-filter) as the console.
    #[must_use]
    pub fn file_appender(mut self, config: FileAppenderConfig) -> Self {
        self.file_appender = Some(config);
        self
    }

    /// Set the context propagators, in order (default `TraceContext` +
    /// `Baggage`). Replaces the `OTEL_PROPAGATORS` default.
    #[must_use]
    pub fn propagators(mut self, propagators: impl IntoIterator<Item = Propagator>) -> Self {
        self.propagators = Some(propagators.into_iter().collect());
        self
    }

    // ── Console & filtering ────────────────────────────────────────

    /// Enable or disable console/stdout output.
    #[must_use]
    pub fn console_output(mut self, enabled: bool) -> Self {
        self.enable_console_output = Some(enabled);
        self
    }

    /// Set the minimum log level.
    #[must_use]
    pub fn log_level(mut self, level: Level) -> Self {
        self.log_level = Some(level);
        self
    }

    /// Set the console output format. An explicitly set format always
    /// wins; without this call the format is auto-detected at init
    /// (pretty on a TTY, JSON otherwise).
    #[must_use]
    pub fn output_format(mut self, format: Format) -> Self {
        self.output_format = Some(format);
        self
    }

    /// Allow a crate to emit logs at the configured level.
    ///
    /// By default all crates are silenced. Call this for each crate
    /// whose logs you want to see.
    #[must_use]
    pub fn allow_crate(mut self, name: impl Into<String>) -> Self {
        self.allowed_crates.push(name.into());
        self
    }

    /// Allow multiple crates to emit logs.
    #[must_use]
    pub fn allow_crates(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for name in names {
            self.allowed_crates.push(name.into());
        }
        self
    }

    /// Add a custom filter directive (tracing-subscriber `EnvFilter` syntax).
    #[must_use]
    pub fn custom_filter(mut self, directive: impl Into<String>) -> Self {
        self.custom_filters.push(directive.into());
        self
    }

    /// Add a custom resource attribute.
    ///
    /// Attributes are applied to the resource after the built-in
    /// detectors and the dedicated identity fields, so an attribute
    /// whose key duplicates an identity key (for example
    /// `service.name`) wins over the dedicated field.
    #[must_use]
    pub fn attribute(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.custom_attributes.push((key.into(), value.into()));
        self
    }

    /// Run a custom resource detector and add the attributes it returns.
    ///
    /// This is the hook for resource attributes spectro does not detect
    /// itself (for example, reading deployment metadata from a file):
    /// the function runs immediately, when this method is called, and
    /// its pairs are stored as custom attributes, applied after the
    /// built-in detectors. Returning an empty list is fine. The function
    /// must not panic: a panicking detector would panic the builder.
    #[must_use]
    pub fn resource_detector(mut self, detect: impl FnOnce() -> Vec<(String, String)>) -> Self {
        self.custom_attributes.extend(detect());
        self
    }

    // ── Build ──────────────────────────────────────────────────────

    /// Build the resolved configuration.
    ///
    /// Resolution: builder values → env vars → hardcoded defaults.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::Error::InvalidConfig`] when a set `OTel`
    /// environment variable cannot be parsed.
    pub fn build(self) -> crate::error::Result<Config> {
        let env = crate::env::read_env()?;
        self.build_with_env(&env)
    }

    /// Build the resolved configuration from explicitly parsed env vars.
    ///
    /// The same resolution as [`Self::build`], but deterministic: tests
    /// pass a parsed map instead of reading the process environment.
    pub(crate) fn build_with_env(self, env: &EnvConfig) -> crate::error::Result<Config> {
        // Identity keys in OTEL_RESOURCE_ATTRIBUTES fill the dedicated
        // fields when the builder and OTEL_SERVICE_NAME leave them unset,
        // and are removed from the attribute list so they cannot later
        // override the dedicated fields.
        let mut resource_attrs = env.resource_attributes.clone();
        let service_name = self
            .service_name
            .or_else(|| env.service_name.clone())
            .or_else(|| take_attr(&mut resource_attrs, "service.name"))
            .unwrap_or_else(|| "unknown-service".to_string());
        let service_version = self
            .service_version
            .or_else(|| take_attr(&mut resource_attrs, "service.version"))
            .unwrap_or_else(|| "0.0.0".to_string());
        let environment = self
            .environment
            .or_else(|| take_attr(&mut resource_attrs, "deployment.environment.name"))
            .unwrap_or_else(|| "development".to_string());
        let service_namespace =
            self.service_namespace.or_else(|| take_attr(&mut resource_attrs, "service.namespace"));
        let service_instance_id = self
            .service_instance_id
            .or_else(|| take_attr(&mut resource_attrs, "service.instance.id"));
        let mut custom_attributes = resource_attrs;
        custom_attributes.extend(self.custom_attributes);

        // Exporter: if explicitly set, use as-is; otherwise build one
        // from env vars when any exporter value is set, else None
        // (send nothing until an endpoint is set).
        let exporter = self.exporter.or_else(|| exporter_from_env(env));

        // Tracing: set → as-is, disabled → None, unset → env/defaults.
        // OTEL_SDK_DISABLED and OTEL_TRACES_EXPORTER=none disable an
        // unset signal; an explicitly built tracing config wins over both.
        let tracing = match self.tracing {
            Maybe::Set(tracing) => Some(tracing),
            Maybe::Disabled => None,
            Maybe::Unset => tracing_from_env(env, exporter.as_ref()),
        };

        // Logs.
        let logs = match self.logs {
            Maybe::Set(logs) => Some(logs),
            Maybe::Disabled => None,
            Maybe::Unset => logs_from_env(env, exporter.as_ref()),
        };

        // Metrics.
        let metrics = match self.metrics {
            Maybe::Set(metrics) => Some(metrics),
            Maybe::Disabled => None,
            Maybe::Unset => metrics_from_env(env, exporter.as_ref()),
        };

        Ok(Config {
            service_name,
            service_version,
            environment,
            service_namespace,
            service_instance_id,
            exporter,
            tracing,
            logs,
            metrics,
            prometheus: self.prometheus.unwrap_or_default(),
            propagators: self
                .propagators
                .or_else(|| env.propagators.clone())
                .unwrap_or_else(|| vec![Propagator::TraceContext, Propagator::Baggage]),
            enable_console_output: self.enable_console_output.unwrap_or(true),
            log_level: self.log_level.unwrap_or_default(),
            output_format: self.output_format,
            allowed_crates: self.allowed_crates,
            custom_filters: self.custom_filters,
            custom_attributes,
            file_appender: self.file_appender,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::config::ExporterKind;

    /// Build an env map from `key=value` pairs.
    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
    }

    /// Parse env vars, then build a config from them.
    fn build_with(pairs: &[(&str, &str)]) -> Config {
        let env = crate::env::read_env_from(&vars(pairs)).unwrap();
        Config::builder().build_with_env(&env).unwrap()
    }

    #[test]
    fn builder_beats_env_beats_defaults() {
        let env = crate::env::read_env_from(&vars(&[
            ("OTEL_SERVICE_NAME", "env-svc"),
            ("OTEL_RESOURCE_ATTRIBUTES", "service.version=9.9.9"),
        ]))
        .unwrap();
        // Builder wins over env.
        let config = Config::builder().service_name("builder-svc").build_with_env(&env).unwrap();
        assert_eq!(config.service_name, "builder-svc");
        // Env fills what the builder leaves unset.
        assert_eq!(config.service_version, "9.9.9");
        // Env wins over the default.
        let config = Config::builder().build_with_env(&env).unwrap();
        assert_eq!(config.service_name, "env-svc");
        // Defaults when nothing is set.
        let empty = crate::env::read_env_from(&vars(&[])).unwrap();
        let config = Config::builder().build_with_env(&empty).unwrap();
        assert_eq!(config.service_name, "unknown-service");
        assert_eq!(config.service_version, "0.0.0");
    }

    #[test]
    fn resource_attributes_fill_identity_and_do_not_leak() {
        let config = build_with(&[(
            "OTEL_RESOURCE_ATTRIBUTES",
            "service.name=attr-svc,service.version=2.0.0,service.namespace=ns,\
             deployment.environment.name=staging,service.instance.id=i-1,team=eng",
        )]);
        assert_eq!(config.service_name, "attr-svc");
        assert_eq!(config.service_version, "2.0.0");
        assert_eq!(config.service_namespace.as_deref(), Some("ns"));
        assert_eq!(config.environment, "staging");
        assert_eq!(config.service_instance_id.as_deref(), Some("i-1"));
        // Only the non-identity attribute remains in the list.
        assert_eq!(config.custom_attributes, vec![("team".to_string(), "eng".to_string())]);
    }

    #[test]
    fn sdk_disabled_disables_unset_signals_only() {
        let config = build_with(&[("OTEL_SDK_DISABLED", "true")]);
        assert!(config.tracing.is_none());
        assert!(config.logs.is_none());
        assert!(config.metrics.is_none());
        // An explicitly built signal wins over the kill-switch.
        let env = crate::env::read_env_from(&vars(&[("OTEL_SDK_DISABLED", "true")])).unwrap();
        let config = Config::builder()
            .tracing(TracingConfig::builder().build())
            .build_with_env(&env)
            .unwrap();
        assert!(config.tracing.is_some());
        assert!(config.logs.is_none());
    }

    #[test]
    fn per_signal_exporter_overrides_generic() {
        let config = build_with(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://generic:4318"),
            ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "http://traces:4318"),
            ("OTEL_EXPORTER_OTLP_TIMEOUT", "1000"),
            ("OTEL_EXPORTER_OTLP_TRACES_TIMEOUT", "2000"),
        ]);
        let tracing = config.tracing.unwrap();
        let traces_exporter = tracing.exporter.unwrap();
        assert_eq!(traces_exporter.endpoint.as_deref(), Some("http://traces:4318"));
        assert_eq!(traces_exporter.timeout, std::time::Duration::from_millis(2000));
        // Metrics and logs keep the generic endpoint and timeout.
        let metrics = config.metrics.unwrap();
        let metrics_exporter = metrics.exporter.unwrap();
        assert_eq!(metrics_exporter.endpoint.as_deref(), Some("http://generic:4318"));
        assert_eq!(metrics_exporter.timeout, std::time::Duration::from_millis(1000));
    }

    #[test]
    fn exporter_kind_none_disables_only_that_signal() {
        let config = build_with(&[("OTEL_TRACES_EXPORTER", "none")]);
        assert!(config.tracing.is_none());
        assert!(config.logs.is_some());
        assert!(config.metrics.is_some());
        let config = build_with(&[("OTEL_METRICS_EXPORTER", "prometheus")]);
        assert_eq!(config.metrics.unwrap().exporter_kind, Some(ExporterKind::Prometheus));
    }

    #[test]
    fn propagators_from_env_and_builder() {
        let config = build_with(&[("OTEL_PROPAGATORS", "b3,jaeger")]);
        assert_eq!(config.propagators, vec![Propagator::B3, Propagator::Jaeger]);
        let env = crate::env::read_env_from(&vars(&[("OTEL_PROPAGATORS", "b3")])).unwrap();
        let config =
            Config::builder().propagators([Propagator::XRay]).build_with_env(&env).unwrap();
        assert_eq!(config.propagators, vec![Propagator::XRay]);
        let config = build_with(&[("OTEL_PROPAGATORS", "none")]);
        assert_eq!(config.propagators, []);
    }

    #[test]
    fn resource_detector_hook_adds_attributes() {
        let env = crate::env::read_env_from(&vars(&[])).unwrap();
        let config = Config::builder()
            .resource_detector(|| vec![("detected".to_string(), "yes".to_string())])
            .build_with_env(&env)
            .unwrap();
        assert!(config.custom_attributes.contains(&("detected".to_string(), "yes".to_string())));
    }
}

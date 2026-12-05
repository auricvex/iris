//! Builder for [`Config`].

use super::{
    Config, Credentials, Exporter, Format, Level, LogsConfig, MetricsConfig, TracingConfig,
};

/// Builder for [`Config`].
///
/// Resolution order: **builder values > env vars > hardcoded defaults**.
///
/// Standard `OTel` environment variables (`OTEL_SERVICE_NAME`,
/// `OTEL_EXPORTER_OTLP_ENDPOINT`, etc.) are read automatically and
/// applied as defaults that builder methods can override.
///
/// # Example
///
/// ```
/// use iris::Config;
///
/// let _config = Config::builder()
///     .service_name("my-service")
///     .service_version("1.0.0")
///     .allow_crate("my_service")
///     .build()?;
/// # Ok::<(), iris::Error>(())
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
    logging: Option<bool>,
    metrics: Maybe<MetricsConfig>,
    enable_console_output: Option<bool>,
    log_level: Option<Level>,
    output_format: Option<Format>,
    allowed_crates: Vec<String>,
    custom_filters: Vec<String>,
    custom_attributes: Vec<(String, String)>,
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
    pub fn logs(mut self, _logs: LogsConfig) -> Self {
        self.logging = Some(true);
        self
    }

    /// Disable OTLP log export.
    #[must_use]
    pub fn disable_logging(mut self) -> Self {
        self.logging = Some(false);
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

    /// Set the console output format.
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
    #[must_use]
    pub fn attribute(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.custom_attributes.push((key.into(), value.into()));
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

        // Exporter: if explicitly set, use as-is; otherwise build one
        // from env vars when any exporter value is set, else None
        // (send nothing until an endpoint is set).
        let exporter = self.exporter.or_else(|| {
            if env.endpoint.is_none()
                && env.protocol.is_none()
                && env.timeout.is_none()
                && env.headers.is_none()
            {
                return None;
            }
            let mut exporter = Exporter::default();
            if let Some(endpoint) = env.endpoint {
                exporter.endpoint = Some(endpoint);
            }
            if let Some(protocol) = env.protocol {
                exporter.protocol = protocol;
            }
            if let Some(timeout) = env.timeout {
                exporter.timeout = timeout;
            }
            if let Some(headers) = env.headers {
                exporter.credentials = Credentials::Headers(headers);
            }
            Some(exporter)
        });

        // Tracing: not-set → defaults + env sampler, disabled → None.
        let tracing = match self.tracing {
            Maybe::Set(tracing) => Some(tracing),
            Maybe::Disabled => None,
            Maybe::Unset => {
                let mut tracing = TracingConfig::default();
                if let Some(sampler) = env.sampler {
                    tracing.sampling = sampler;
                }
                Some(tracing)
            }
        };

        // Metrics.
        let metrics = match self.metrics {
            Maybe::Set(metrics) => Some(metrics),
            Maybe::Disabled => None,
            Maybe::Unset => Some(MetricsConfig::default()),
        };

        Ok(Config {
            service_name: self
                .service_name
                .or(env.service_name)
                .unwrap_or_else(|| "unknown-service".to_string()),
            service_version: self.service_version.unwrap_or_else(|| "0.0.0".to_string()),
            environment: self.environment.unwrap_or_else(|| "development".to_string()),
            service_namespace: self.service_namespace,
            service_instance_id: self.service_instance_id,
            exporter,
            tracing,
            logging: self.logging.unwrap_or(true),
            metrics,
            enable_console_output: self.enable_console_output.unwrap_or(true),
            log_level: self.log_level.unwrap_or_default(),
            output_format: self.output_format.unwrap_or_default(),
            allowed_crates: self.allowed_crates,
            custom_filters: self.custom_filters,
            custom_attributes: self.custom_attributes,
        })
    }
}

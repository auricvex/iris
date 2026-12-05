//! Configuration for the observability stack.
//!
//! Provides composable sub-configurations with builder patterns for
//! fine-grained control over exporter, tracing, and metrics settings.
//!
//! Resolution order: **builder values > environment variables >
//! hardcoded defaults**. Environment variables are read automatically
//! and applied as defaults that builder methods can override; a bad
//! env var value fails [`ConfigBuilder::build`] with an error naming
//! the variable instead of being silently ignored.

pub mod builder;
pub mod credentials;
pub mod exporter;
pub mod level;
pub mod protocol;
pub mod sampling;
pub mod signals;

pub use builder::ConfigBuilder;
pub use credentials::Credentials;
pub use exporter::{Exporter, ExporterBuilder};
pub use level::{Format, Level};
pub use protocol::Protocol;
pub use sampling::{ParentBased, Sampling};
pub use signals::{
    LogsConfig, LogsConfigBuilder, MetricsConfig, MetricsConfigBuilder, TracingConfig,
    TracingConfigBuilder,
};

/// Resolved configuration for the observability stack.
///
/// Construct via [`ConfigBuilder`]. Fields are private to the crate;
/// other modules in this crate read them directly.
//
// The namespace / instance-id / custom-attribute fields are only read by
// the resource builder, which is compiled out when no signal feature is
// enabled; that combination would otherwise warn as dead code.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Config {
    pub(crate) service_name: String,
    pub(crate) service_version: String,
    pub(crate) environment: String,
    pub(crate) service_namespace: Option<String>,
    pub(crate) service_instance_id: Option<String>,
    /// `Some(exporter)` = export telemetry, `None` = console only:
    /// nothing is sent until an endpoint is configured.
    pub(crate) exporter: Option<Exporter>,
    /// `Some(config)` = tracing enabled, `None` = disabled.
    pub(crate) tracing: Option<TracingConfig>,
    /// Whether OTLP log export is enabled.
    pub(crate) logging: bool,
    /// `Some(config)` = metrics enabled, `None` = disabled.
    pub(crate) metrics: Option<MetricsConfig>,
    pub(crate) enable_console_output: bool,
    pub(crate) log_level: Level,
    pub(crate) output_format: Format,
    pub(crate) allowed_crates: Vec<String>,
    pub(crate) custom_filters: Vec<String>,
    pub(crate) custom_attributes: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            service_name: "unknown-service".to_string(),
            service_version: "0.0.0".to_string(),
            environment: "development".to_string(),
            service_namespace: None,
            service_instance_id: None,
            exporter: None,
            tracing: Some(TracingConfig::default()),
            logging: true,
            metrics: Some(MetricsConfig::default()),
            enable_console_output: true,
            log_level: Level::Info,
            output_format: Format::Pretty,
            allowed_crates: Vec::new(),
            custom_filters: Vec::new(),
            custom_attributes: Vec::new(),
        }
    }
}

impl Config {
    /// Create a new builder.
    #[must_use]
    pub fn builder() -> ConfigBuilder {
        ConfigBuilder::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_defaults() {
        let config = Config::builder().build().unwrap();
        assert_eq!(config.service_name, "unknown-service");
        assert!(config.exporter.is_none());
        assert!(config.tracing.is_some());
        assert!(config.logging);
        assert!(config.metrics.is_some());
        assert!(config.enable_console_output);
    }

    #[test]
    fn builder_with_service_info() {
        let config = Config::builder()
            .service_name("test-svc")
            .service_version("1.0.0")
            .environment("test")
            .build()
            .unwrap();

        assert_eq!(config.service_name, "test-svc");
        assert_eq!(config.service_version, "1.0.0");
        assert_eq!(config.environment, "test");
    }

    #[test]
    fn builder_with_exporter() {
        let config = Config::builder()
            .exporter(
                Exporter::builder()
                    .endpoint("https://otel.example.com:4317")
                    .bearer_token("my-token")
                    .build(),
            )
            .build()
            .unwrap();

        let exporter = config.exporter.unwrap();
        assert_eq!(exporter.endpoint.as_deref(), Some("https://otel.example.com:4317"));
        assert!(matches!(exporter.credentials, Credentials::Bearer(_)));
    }

    #[test]
    fn builder_disable_tracing() {
        let config = Config::builder().disable_tracing().build().unwrap();
        assert!(config.tracing.is_none());
    }

    #[test]
    fn builder_disable_metrics() {
        let config = Config::builder().disable_metrics().build().unwrap();
        assert!(config.metrics.is_none());
    }

    #[test]
    fn builder_disable_and_enable_logging() {
        let config = Config::builder().disable_logging().build().unwrap();
        assert!(!config.logging);
        let config = Config::builder().logs(LogsConfig).build().unwrap();
        assert!(config.logging);
    }

    #[test]
    fn trace_id_ratio_preserved() {
        let config = Config::builder()
            .tracing(TracingConfig::builder().sampling(Sampling::trace_id_ratio(0.1)).build())
            .build()
            .unwrap();
        assert_eq!(
            config.tracing.map(|tracing| tracing.sampling),
            Some(Sampling::TraceIdRatio(0.1))
        );
    }
}

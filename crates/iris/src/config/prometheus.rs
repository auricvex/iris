//! Prometheus scrape configuration.
//!
//! Settings for the Prometheus scrape endpoint (MS4, M13): the mountable
//! handler renders from the meter provider, and the standalone listener
//! serves it over HTTP. There is no `OTEL_*` environment variable for
//! these settings — the OpenTelemetry spec defines none for a scrape
//! listener — so they are builder-only.
//!
//! Defaults: the listener is enabled, binds `0.0.0.0:9464`, and serves
//! `/metrics`. Disable it with
//! [`PrometheusConfigBuilder::listener_enabled`] when the handler is
//! mounted on the application's own server instead (via
//! `Metrics::scraper`).

use std::net::SocketAddr;

/// Default scrape path served by the standalone listener.
pub const DEFAULT_PATH: &str = "/metrics";

/// Prometheus scrape configuration.
///
/// Construct with [`PrometheusConfig::builder`]; pass the built config
/// to `ConfigBuilder::prometheus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrometheusConfig {
    /// Whether `init()` starts the standalone listener when the metrics
    /// exporter is Prometheus. `false` means the handler is mounted
    /// elsewhere; `Metrics::scraper` still renders on demand.
    pub(crate) listener_enabled: bool,
    /// Address the standalone listener binds. The port may be `0` for an
    /// ephemeral port; read the bound address back from
    /// `Guard::prometheus_addr`.
    pub(crate) listen_addr: SocketAddr,
    /// Path the listener serves metrics on, always starting with `/`.
    pub(crate) path: String,
}

impl Default for PrometheusConfig {
    fn default() -> Self {
        Self {
            listener_enabled: true,
            listen_addr: SocketAddr::from(([0, 0, 0, 0], 9464)),
            path: DEFAULT_PATH.to_string(),
        }
    }
}

impl PrometheusConfig {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> PrometheusConfigBuilder {
        PrometheusConfigBuilder::new()
    }
}

/// Builder for [`PrometheusConfig`].
#[derive(Debug, Clone, Default)]
pub struct PrometheusConfigBuilder {
    config: PrometheusConfig,
}

impl PrometheusConfigBuilder {
    /// Create a new builder with defaults.
    #[must_use]
    pub fn new() -> Self {
        Self { config: PrometheusConfig::default() }
    }

    /// Enable or disable the standalone listener started by `init()`.
    /// Disabling it does not disable scraping: mount the handler from
    /// `Metrics::scraper` on the application's own server.
    #[must_use]
    pub fn listener_enabled(mut self, enabled: bool) -> Self {
        self.config.listener_enabled = enabled;
        self
    }

    /// Set the address the standalone listener binds. Use port `0` for
    /// an ephemeral port (tests do this; see `Guard::prometheus_addr`).
    #[must_use]
    pub fn listen_addr(mut self, addr: SocketAddr) -> Self {
        self.config.listen_addr = addr;
        self
    }

    /// Set the path the listener serves metrics on. A missing leading
    /// `/` is added; an empty path becomes [`DEFAULT_PATH`].
    #[must_use]
    pub fn path(mut self, path: impl Into<String>) -> Self {
        let path = path.into();
        self.config.path = if path.is_empty() {
            DEFAULT_PATH.to_string()
        } else if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        self
    }

    /// Build the Prometheus configuration.
    #[must_use]
    pub fn build(self) -> PrometheusConfig {
        self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_listener_on_9464_and_metrics_path() {
        let config = PrometheusConfig::default();
        assert!(config.listener_enabled);
        assert_eq!(config.listen_addr, SocketAddr::from(([0, 0, 0, 0], 9464)));
        assert_eq!(config.path, "/metrics");
    }

    #[test]
    fn builder_sets_every_field() {
        let config = PrometheusConfig::builder()
            .listener_enabled(false)
            .listen_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
            .path("custom")
            .build();
        assert!(!config.listener_enabled);
        assert_eq!(config.listen_addr, SocketAddr::from(([127, 0, 0, 1], 0)));
        assert_eq!(config.path, "/custom");
    }

    #[test]
    fn path_normalizes_missing_slash_and_empty() {
        assert_eq!(PrometheusConfig::builder().path("/ok").build().path, "/ok");
        assert_eq!(PrometheusConfig::builder().path("").build().path, "/metrics");
    }
}

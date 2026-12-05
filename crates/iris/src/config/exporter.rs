//! OTLP exporter connection configuration.

use std::collections::HashMap;
use std::time::Duration;

use super::{Credentials, Protocol};

/// OTLP exporter connection configuration.
///
/// An exporter with no endpoint sends nothing: telemetry is only
/// exported once an endpoint is set, either here or via the
/// `OTEL_EXPORTER_OTLP_ENDPOINT` environment variable.
#[derive(Debug, Clone)]
pub struct Exporter {
    pub(crate) endpoint: Option<String>,
    pub(crate) protocol: Protocol,
    pub(crate) timeout: Duration,
    pub(crate) credentials: Credentials,
}

impl Default for Exporter {
    fn default() -> Self {
        Self {
            endpoint: None,
            protocol: Protocol::default(),
            timeout: Duration::from_secs(10),
            credentials: Credentials::None,
        }
    }
}

impl Exporter {
    /// Create a builder.
    #[must_use]
    pub fn builder() -> ExporterBuilder {
        ExporterBuilder::new()
    }
}

/// Builder for [`Exporter`].
#[derive(Debug, Clone, Default)]
pub struct ExporterBuilder {
    exporter: Exporter,
}

impl ExporterBuilder {
    /// Create a new builder with defaults.
    #[must_use]
    pub fn new() -> Self {
        Self { exporter: Exporter::default() }
    }

    /// Set the OTLP collector endpoint. Until an endpoint is set, the
    /// exporter sends nothing.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.exporter.endpoint = Some(endpoint.into());
        self
    }

    /// Set the OTLP protocol.
    #[must_use]
    pub const fn protocol(mut self, protocol: Protocol) -> Self {
        self.exporter.protocol = protocol;
        self
    }

    /// Set the export timeout.
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.exporter.timeout = timeout;
        self
    }

    /// Set bearer token authentication.
    #[must_use]
    pub fn bearer_token(mut self, token: impl Into<String>) -> Self {
        self.exporter.credentials = Credentials::Bearer(token.into());
        self
    }

    /// Set basic authentication.
    #[must_use]
    pub fn basic_auth(mut self, username: impl Into<String>, password: impl Into<String>) -> Self {
        self.exporter.credentials =
            Credentials::Basic { username: username.into(), password: password.into() };
        self
    }

    /// Add a custom header. Can be called multiple times; the first call
    /// replaces any other credential kind with a header map.
    #[must_use]
    pub fn header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Credentials::Headers(headers) = &mut self.exporter.credentials {
            headers.insert(key.into(), value.into());
        } else {
            let mut headers = HashMap::new();
            headers.insert(key.into(), value.into());
            self.exporter.credentials = Credentials::Headers(headers);
        }
        self
    }

    /// Set custom headers, replacing any existing credentials.
    #[must_use]
    pub fn headers(mut self, headers: HashMap<String, String>) -> Self {
        self.exporter.credentials = Credentials::Headers(headers);
        self
    }

    /// Build the exporter configuration.
    #[must_use]
    pub fn build(self) -> Exporter {
        self.exporter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exporter_defaults_send_nothing() {
        let exporter = Exporter::builder().build();
        assert!(exporter.endpoint.is_none());
        assert_eq!(exporter.protocol, Protocol::HttpProtobuf);
        assert_eq!(exporter.timeout, Duration::from_secs(10));
        assert!(matches!(exporter.credentials, Credentials::None));
    }

    #[test]
    fn exporter_header_accumulation() {
        let exporter =
            Exporter::builder().header("x-api-key", "abc").header("x-team", "eng").build();

        match exporter.credentials {
            Credentials::Headers(headers) => {
                assert_eq!(headers.get("x-api-key").unwrap(), "abc");
                assert_eq!(headers.get("x-team").unwrap(), "eng");
            }
            _ => panic!("expected Headers"),
        }
    }
}

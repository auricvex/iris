//! OTLP exporter connection configuration.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use super::{Credentials, Protocol};

/// Compression for OTLP export.
///
/// Only the values the spec's `OTEL_EXPORTER_OTLP_COMPRESSION` variable
/// accepts are offered: `gzip` or `none`. (The SDK also knows `zstd`,
/// but it is not a spec value for the environment variable, so iris does
/// not expose it.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compression {
    /// No compression (default).
    #[default]
    None,
    /// gzip compression.
    Gzip,
}

impl Compression {
    /// Returns the environment-variable name for this compression.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Gzip => "gzip",
        }
    }
}

impl FromStr for Compression {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "none" => Ok(Self::None),
            "gzip" => Ok(Self::Gzip),
            other => Err(format!("unknown compression: {other}")),
        }
    }
}

impl std::fmt::Display for Compression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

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
    /// Compression; `None` means "unset" (no compression).
    pub(crate) compression: Option<Compression>,
}

impl Default for Exporter {
    fn default() -> Self {
        Self {
            endpoint: None,
            protocol: Protocol::default(),
            timeout: Duration::from_secs(10),
            credentials: Credentials::None,
            compression: None,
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

    /// Set the compression for OTLP export (`gzip` or `none`).
    #[must_use]
    pub const fn compression(mut self, compression: Compression) -> Self {
        self.exporter.compression = Some(compression);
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
        assert_eq!(exporter.compression, None);
    }

    #[test]
    fn compression_parsing() {
        assert_eq!("gzip".parse::<Compression>().unwrap(), Compression::Gzip);
        assert_eq!("NONE".parse::<Compression>().unwrap(), Compression::None);
        assert!("zstd".parse::<Compression>().is_err());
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

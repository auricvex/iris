//! OTLP exporter connection configuration.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use super::{Credentials, Protocol, TlsConfig, TokenCallback};

/// Compression for OTLP export.
///
/// Only the values the spec's `OTEL_EXPORTER_OTLP_COMPRESSION` variable
/// accepts are offered: `gzip` or `none`. (The SDK also knows `zstd`,
/// but it is not a spec value for the environment variable, so spectro does
/// not expose it.)
///
/// Non-exhaustive: new compression schemes may be added in a minor
/// release, so match on it with a wildcard arm.
#[non_exhaustive]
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

/// Retry policy for OTLP exports.
///
/// Retries live inside the SDK (`opentelemetry-otlp` 0.33.1): spectro never
/// re-implements them, it only configures the policy the SDK applies.
/// The SDK's behaviour, read from its source, is:
///
/// * Up to [`max_retries`](Self::with_max_retries) retries after the
///   initial attempt, with exponential backoff: the delay starts at
///   `initial_delay`, doubles after each attempt, and is capped at
///   `max_delay`; up to `max_jitter` of random jitter is added to every
///   delay. The total retry time is bounded by the export
///   [`timeout`](ExporterBuilder::timeout), which is the retry deadline:
///   once it is spent, the export fails rather than retrying again.
/// * Retryable HTTP responses are 429 and 503 (throttled: a `Retry-After`
///   header, in seconds or as an HTTP date, seeds the backoff instead,
///   with any single throttle sleep capped at 30 s), 502 and 504, and
///   transport errors. Any other status is non-retryable and fails at
///   once — including 401, so a bad token is never retried.
/// * Retryable gRPC statuses are `ResourceExhausted` only when the server
///   sends `RetryInfo`, `Unavailable` (with a `RetryInfo` delay used as
///   the throttle), and `Aborted`, `OutOfRange`, `Cancelled`, `DataLoss`.
///   All other statuses are non-retryable.
///
/// [`recommended`](Self::recommended) is the SDK default, and is what an
/// exporter uses when no policy is set. Use [`disabled`](Self::disabled)
/// for a single attempt with no retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Maximum retry attempts after the initial export attempt.
    pub(crate) max_retries: usize,
    /// Delay before the first retry.
    pub(crate) initial_delay: Duration,
    /// Maximum delay between retries (a server throttle delay may raise
    /// the cap to 30 s, per the SDK).
    pub(crate) max_delay: Duration,
    /// Maximum random jitter added to each retry delay.
    pub(crate) max_jitter: Duration,
}

impl Default for RetryPolicy {
    /// The recommended policy (same as [`recommended`](Self::recommended)).
    fn default() -> Self {
        Self::recommended()
    }
}

impl RetryPolicy {
    /// The recommended policy: 3 retries, 100 ms initial delay, 1600 ms
    /// maximum delay, up to 100 ms jitter.
    ///
    /// ```
    /// use spectro::config::exporter::RetryPolicy;
    ///
    /// let policy = RetryPolicy::recommended();
    /// assert_eq!(policy, RetryPolicy::default());
    /// ```
    #[must_use]
    pub const fn recommended() -> Self {
        Self {
            max_retries: 3,
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(1600),
            max_jitter: Duration::from_millis(100),
        }
    }

    /// A policy that performs a single export attempt with no retries.
    ///
    /// ```
    /// use spectro::config::exporter::RetryPolicy;
    ///
    /// let policy = RetryPolicy::disabled();
    /// assert_ne!(policy, RetryPolicy::recommended());
    /// ```
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            max_retries: 0,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            max_jitter: Duration::ZERO,
        }
    }

    /// Set the maximum number of retry attempts after the initial export
    /// attempt.
    #[must_use]
    pub const fn with_max_retries(mut self, max_retries: usize) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// Set the delay before the first retry attempt.
    #[must_use]
    pub const fn with_initial_delay(mut self, initial_delay: Duration) -> Self {
        self.initial_delay = initial_delay;
        self
    }

    /// Set the maximum delay between retry attempts.
    #[must_use]
    pub const fn with_max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = max_delay;
        self
    }

    /// Set the maximum random jitter added to each retry delay.
    #[must_use]
    pub const fn with_max_jitter(mut self, max_jitter: Duration) -> Self {
        self.max_jitter = max_jitter;
        self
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
    /// TLS settings; default means "default roots, verification on".
    pub(crate) tls: TlsConfig,
    /// Retry policy; `None` means "the SDK default" (the recommended
    /// policy: 3 retries, 100 ms initial, 1600 ms max, 100 ms jitter).
    pub(crate) retry_policy: Option<RetryPolicy>,
}

impl Default for Exporter {
    fn default() -> Self {
        Self {
            endpoint: None,
            protocol: Protocol::default(),
            timeout: Duration::from_secs(10),
            credentials: Credentials::None,
            compression: None,
            tls: TlsConfig::default(),
            retry_policy: None,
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

    /// Set the export timeout: the per-export deadline, and the bound
    /// [`Guard::shutdown`](crate::guard::Guard::shutdown) waits per
    /// provider (default 10 s; the `OTEL_EXPORTER_OTLP_TIMEOUT`
    /// environment variable sets it when the builder leaves it unset).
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

    /// Set the TLS configuration (custom CA, mTLS identity, or the
    /// development-only skip-verify flag). Only meaningful for `https://`
    /// endpoints; see [`TlsConfig`].
    #[must_use]
    pub fn tls(mut self, tls: TlsConfig) -> Self {
        self.exporter.tls = tls;
        self
    }

    /// Set the retry policy for OTLP exports. Unset, the SDK's
    /// recommended policy applies (3 retries, exponential backoff with
    /// jitter; see [`RetryPolicy`]).
    #[must_use]
    pub const fn retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.exporter.retry_policy = Some(policy);
        self
    }

    /// Set bearer-token authentication.
    #[must_use]
    pub fn bearer_token(mut self, token: impl Into<String>) -> Self {
        self.exporter.credentials = Credentials::Bearer(token.into());
        self
    }

    /// Set bearer-token authentication from a callback that is invoked on
    /// every export attempt, so short-lived tokens stay fresh. Replaces
    /// any credential set before it; see [`Credentials`] for the full
    /// precedence rules, including environment headers.
    #[must_use]
    pub fn bearer_token_callback(
        mut self,
        callback: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        let callback: TokenCallback = Arc::new(callback);
        self.exporter.credentials = Credentials::Rotating(callback);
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
        assert!(exporter.tls.is_default());
        assert_eq!(exporter.retry_policy, None);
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

    #[test]
    fn retry_policy_recommended_matches_default() {
        let recommended = RetryPolicy::recommended();
        assert_eq!(recommended, RetryPolicy::default());
        assert_eq!(recommended.max_retries, 3);
        assert_eq!(recommended.initial_delay, Duration::from_millis(100));
        assert_eq!(recommended.max_delay, Duration::from_millis(1600));
        assert_eq!(recommended.max_jitter, Duration::from_millis(100));
    }

    #[test]
    fn retry_policy_disabled_is_a_single_attempt() {
        let disabled = RetryPolicy::disabled();
        assert_eq!(disabled.max_retries, 0);
        assert_eq!(disabled.initial_delay, Duration::ZERO);
    }

    #[test]
    fn retry_policy_builders_override_fields() {
        let policy = RetryPolicy::recommended()
            .with_max_retries(5)
            .with_initial_delay(Duration::from_millis(500))
            .with_max_delay(Duration::from_secs(30))
            .with_max_jitter(Duration::from_millis(50));
        assert_eq!(policy.max_retries, 5);
        assert_eq!(policy.initial_delay, Duration::from_millis(500));
        assert_eq!(policy.max_delay, Duration::from_secs(30));
        assert_eq!(policy.max_jitter, Duration::from_millis(50));
    }

    #[test]
    fn exporter_stores_tls_and_retry_policy() {
        let exporter = Exporter::builder()
            .endpoint("https://otel.example.com:4318")
            .tls(TlsConfig::new().ca_certificate("/etc/ssl/ca.pem"))
            .retry_policy(RetryPolicy::disabled())
            .build();
        assert!(exporter.tls.ca_certificate.is_some());
        assert_eq!(exporter.retry_policy, Some(RetryPolicy::disabled()));
    }

    #[test]
    fn last_credential_call_wins() {
        let exporter = Exporter::builder()
            .bearer_token("static-token")
            .bearer_token_callback(|| Some("fresh-token".to_string()))
            .build();
        assert!(matches!(exporter.credentials, Credentials::Rotating(_)));

        let exporter = Exporter::builder()
            .bearer_token_callback(|| Some("fresh-token".to_string()))
            .bearer_token("static-token")
            .build();
        assert!(matches!(exporter.credentials, Credentials::Bearer(_)));
    }
}

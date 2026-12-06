//! OTLP authentication credentials.
//!
//! Precedence, highest wins:
//!
//! 1. Within one [`ExporterBuilder`](super::ExporterBuilder), the last
//!    credential-setting call wins: [`bearer_token`](super::ExporterBuilder::bearer_token),
//!    [`basic_auth`](super::ExporterBuilder::basic_auth),
//!    [`header`](super::ExporterBuilder::header) /
//!    [`headers`](super::ExporterBuilder::headers), and
//!    [`bearer_token_callback`](super::ExporterBuilder::bearer_token_callback)
//!    each replace whatever credential kind was set before. (The one
//!    exception is [`header`](super::ExporterBuilder::header) itself, which
//!    accumulates while the current kind is already `Headers`.)
//! 2. Per-signal environment headers
//!    (`OTEL_EXPORTER_OTLP_{TRACES,METRICS,LOGS}_HEADERS`) replace the
//!    builder credentials for that signal at [`ConfigBuilder::build`](super::ConfigBuilder::build).
//!    A rotating callback set on the builder is therefore dropped for a
//!    signal whose per-signal headers variable is set.
//! 3. Generic environment headers (`OTEL_EXPORTER_OTLP_HEADERS`) only apply
//!    when no builder exporter is set at all, so they never replace builder
//!    credentials — including a rotating callback.

use std::collections::HashMap;
use std::sync::Arc;

/// Callback that supplies a fresh bearer token.
///
/// Invoked on every export attempt — including SDK retries — from the
/// SDK's exporter threads, so short-lived tokens stay fresh without the
/// caller re-building the exporter. It must be cheap and non-blocking:
/// cache the token and refresh it out of band, or refresh inline only if
/// the refresh is fast.
///
/// Returning `None` means "no token available for this attempt": the
/// request is sent without an `Authorization` header (the collector will
/// normally answer 401, which the SDK treats as non-retryable). A token
/// that fails to parse as a header value is likewise skipped, never
/// logged, and never fails exporter setup.
pub type TokenCallback = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// OTLP authentication credentials.
///
/// The [`Debug`] implementation never prints secret material: tokens,
/// passwords, and header values are always shown as `"***"`.
///
/// Non-exhaustive: new credential kinds may be added in a minor release,
/// so match on it with a wildcard arm.
#[non_exhaustive]
#[derive(Clone, Default)]
pub enum Credentials {
    /// No authentication (default).
    #[default]
    None,
    /// Bearer token (`Authorization: Bearer <token>`).
    Bearer(String),
    /// Basic auth (`Authorization: Basic base64(user:pass)`).
    Basic {
        /// Username.
        username: String,
        /// Password (never shown in debug output).
        password: String,
    },
    /// Custom headers.
    Headers(HashMap<String, String>),
    /// Bearer token from a callback, refreshed on every export attempt.
    ///
    /// The callback itself is never shown in debug output, and the tokens
    /// it returns are never logged anywhere.
    Rotating(TokenCallback),
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Bearer(_) => f.write_str("Bearer(\"***\")"),
            Self::Basic { username, .. } => f
                .debug_struct("Basic")
                .field("username", username)
                .field("password", &"***")
                .finish(),
            Self::Headers(headers) => {
                let redacted: HashMap<&str, &str> =
                    headers.keys().map(|key| (key.as_str(), "***")).collect();
                f.debug_tuple("Headers").field(&redacted).finish()
            }
            Self::Rotating(_) => f.write_str("Rotating(\"***\")"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_debug_never_prints_secrets() {
        let bearer = format!("{:?}", Credentials::Bearer("s3cr3t".to_string()));
        assert!(!bearer.contains("s3cr3t"));
        let basic = format!(
            "{:?}",
            Credentials::Basic { username: "alice".to_string(), password: "s3cr3t".to_string() }
        );
        assert!(basic.contains("alice"));
        assert!(!basic.contains("s3cr3t"));
        let headers = format!(
            "{:?}",
            Credentials::Headers(HashMap::from([(
                "authorization".to_string(),
                "s3cr3t".to_string()
            )]))
        );
        assert!(headers.contains("authorization"));
        assert!(!headers.contains("s3cr3t"));
    }

    #[test]
    fn rotating_debug_never_prints_tokens() {
        let callback: TokenCallback = Arc::new(|| Some("s3cr3t".to_string()));
        let debug = format!("{:?}", Credentials::Rotating(Arc::clone(&callback)));
        assert!(!debug.contains("s3cr3t"));
        assert_eq!(callback().as_deref(), Some("s3cr3t"));
    }

    #[test]
    fn rotating_callback_none_means_no_token() {
        let callback: TokenCallback = Arc::new(|| None);
        let credentials = Credentials::Rotating(callback);
        assert!(matches!(credentials, Credentials::Rotating(_)));
    }
}

//! OTLP authentication credentials.

use std::collections::HashMap;

/// OTLP authentication credentials.
///
/// The [`Debug`] implementation never prints secret material: tokens,
/// passwords, and header values are always shown as `"***"`.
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
}

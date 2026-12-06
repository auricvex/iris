//! Redaction of sensitive values before they are recorded.
//!
//! A redactor decides what value is recorded for a field, before export
//! or local logging. Built-in patterns arrive in v1.1 (S3); in v1.0 only
//! the trait exists so adding them later is not a breaking change.

/// Decides what value is recorded for a field.
///
/// Implementations must never return secrets (tokens, passwords, keys)
/// unchanged when the field or value looks sensitive.
pub trait Redactor: Send + Sync + std::fmt::Debug {
    /// Returns the value to record for `field`: the original value, or a
    /// redacted replacement.
    fn redact(&self, field: &str, value: &str) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Toy redactor used only to exercise the trait contract.
    #[derive(Debug)]
    struct PasswordRedactor;

    impl Redactor for PasswordRedactor {
        fn redact(&self, field: &str, value: &str) -> String {
            if field == "password" { "[redacted]".to_string() } else { value.to_string() }
        }
    }

    #[test]
    fn redacts_sensitive_field_and_passes_other_fields_through() {
        let redactor = PasswordRedactor;
        assert_eq!(redactor.redact("password", "hunter2"), "[redacted]");
        assert_eq!(redactor.redact("username", "ade"), "ade");
    }
}

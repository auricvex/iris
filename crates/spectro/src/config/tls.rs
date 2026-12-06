//! TLS configuration for OTLP exporters.
//!
//! TLS settings are only meaningful for `https://` endpoints: building an
//! exporter for an `http://` (or scheme-less) endpoint with any TLS setting
//! fails with [`Error::InvalidConfig`]. The default is rustls with the
//! webpki (Mozilla) roots for gRPC and the platform roots for HTTP; a
//! custom CA is *added* to those roots, never a replacement for them.
//!
//! `insecure_skip_verify` is an explicit development-only escape hatch:
//! it is builder-only (there is no environment variable for it), it only
//! applies to the HTTP transport — tonic exposes no skip-verify option,
//! so setting it with the gRPC protocol fails exporter build — and it
//! must never be used in production: it disables server certificate
//! verification entirely, so any certificate (including an attacker's)
//! is accepted.

use std::path::PathBuf;

use crate::error::{Error, Result};

/// TLS configuration for OTLP exporters.
///
/// All paths point at PEM files and are read when the exporter is built,
/// so a missing or unreadable file fails exporter build with a typed
/// error naming the field — never at first export, and never silently.
#[derive(Debug, Clone, Default)]
pub struct TlsConfig {
    /// Path to a PEM file with extra CA certificate(s) to trust, in
    /// addition to the default roots.
    pub(crate) ca_certificate: Option<PathBuf>,
    /// Path to a PEM file with the mTLS client certificate.
    /// Requires [`client_key`](Self::client_key) to be set as well.
    pub(crate) client_certificate: Option<PathBuf>,
    /// Path to a PEM file with the mTLS client private key.
    /// Requires [`client_certificate`](Self::client_certificate) to be set
    /// as well.
    pub(crate) client_key: Option<PathBuf>,
    /// Skip server certificate verification. Development only, HTTP only;
    /// see the module docs. Never use in production.
    pub(crate) insecure_skip_verify: bool,
}

impl TlsConfig {
    /// Create a TLS config with defaults (default roots, no custom CA,
    /// no client identity, verification on).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Trust the CA certificate(s) in this PEM file, in addition to the
    /// default roots.
    #[must_use]
    pub fn ca_certificate(mut self, path: impl Into<PathBuf>) -> Self {
        self.ca_certificate = Some(path.into());
        self
    }

    /// Present this PEM client certificate for mTLS. Also requires
    /// [`client_key`](Self::client_key).
    #[must_use]
    pub fn client_certificate(mut self, path: impl Into<PathBuf>) -> Self {
        self.client_certificate = Some(path.into());
        self
    }

    /// Use this PEM private key for mTLS. Also requires
    /// [`client_certificate`](Self::client_certificate).
    #[must_use]
    pub fn client_key(mut self, path: impl Into<PathBuf>) -> Self {
        self.client_key = Some(path.into());
        self
    }

    /// Skip server certificate verification.
    ///
    /// # Safety
    ///
    /// Development only, HTTP only, never production. This disables all
    /// server authentication: any certificate is accepted, so a
    /// man-in-the-middle can intercept telemetry (including bearer
    /// tokens). With the gRPC protocol, exporter build fails instead —
    /// tonic offers no skip-verify option. Prefer a custom CA
    /// ([`ca_certificate`](Self::ca_certificate)) for test collectors.
    #[must_use]
    pub fn insecure_skip_verify(mut self) -> Self {
        self.insecure_skip_verify = true;
        self
    }

    /// Whether any TLS setting differs from the default.
    #[must_use]
    #[allow(dead_code)] // only called from transport/ (compiled out without it)
    pub(crate) const fn is_default(&self) -> bool {
        self.ca_certificate.is_none()
            && self.client_certificate.is_none()
            && self.client_key.is_none()
            && !self.insecure_skip_verify
    }

    /// Read the PEM files named by this config.
    ///
    /// A client certificate without a key (or vice versa), an unreadable
    /// file, and a CA file containing no PEM certificate block are all
    /// [`Error::InvalidConfig`] naming the field. The certificate-block
    /// check is needed because tonic silently accepts a CA file with no
    /// certificates (the failure would only surface at the first export);
    /// reqwest rejects such a file at build. File contents are never
    /// included in an error message.
    #[allow(dead_code)] // only called from transport/ (compiled out without it)
    pub(crate) fn load(&self) -> Result<LoadedTls> {
        if self.client_certificate.is_some() != self.client_key.is_some() {
            return Err(Error::invalid_config(
                "exporter.tls.client_certificate",
                "mTLS needs both a client certificate and a client key",
            ));
        }
        let read = |field: &'static str, path: &Option<PathBuf>| -> Result<Option<Vec<u8>>> {
            match path {
                None => Ok(None),
                Some(path) => std::fs::read(path).map(Some).map_err(|e| {
                    Error::invalid_config(field, format!("cannot read {}: {e}", path.display()))
                }),
            }
        };
        let ca_pem = read("exporter.tls.ca_certificate", &self.ca_certificate)?;
        if let Some(ca_pem) = &ca_pem {
            if !String::from_utf8_lossy(ca_pem).contains("-----BEGIN CERTIFICATE-----") {
                return Err(Error::invalid_config(
                    "exporter.tls.ca_certificate",
                    "CA file contains no PEM certificate",
                ));
            }
        }
        Ok(LoadedTls {
            ca_pem,
            client_cert_pem: read("exporter.tls.client_certificate", &self.client_certificate)?,
            client_key_pem: read("exporter.tls.client_key", &self.client_key)?,
            insecure_skip_verify: self.insecure_skip_verify,
        })
    }
}

/// PEM material loaded from the paths in a [`TlsConfig`].
///
/// The `Debug` implementation shows only whether each item is present,
/// never its contents: the client key is secret material.
#[allow(dead_code)] // only constructed from transport/ (compiled out without it)
pub(crate) struct LoadedTls {
    /// Extra CA certificate(s), PEM-encoded.
    pub(crate) ca_pem: Option<Vec<u8>>,
    /// mTLS client certificate, PEM-encoded.
    pub(crate) client_cert_pem: Option<Vec<u8>>,
    /// mTLS client private key, PEM-encoded.
    pub(crate) client_key_pem: Option<Vec<u8>>,
    /// Skip server certificate verification (HTTP only).
    pub(crate) insecure_skip_verify: bool,
}

impl std::fmt::Debug for LoadedTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedTls")
            .field("ca_pem", &self.ca_pem.as_ref().map(Vec::len))
            .field("client_cert_pem", &self.client_cert_pem.as_ref().map(Vec::len))
            .field("client_key_pem", &self.client_key_pem.as_ref().map(Vec::len))
            .field("insecure_skip_verify", &self.insecure_skip_verify)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_config_defaults_are_empty() {
        let config = TlsConfig::new();
        assert!(config.is_default());
        assert!(!config.insecure_skip_verify);
    }

    #[test]
    fn tls_config_builder_sets_fields() {
        let config = TlsConfig::new()
            .ca_certificate("/etc/ssl/ca.pem")
            .client_certificate("/etc/ssl/client.pem")
            .client_key("/etc/ssl/client-key.pem")
            .insecure_skip_verify();
        assert!(!config.is_default());
        assert!(config.insecure_skip_verify);
    }

    #[test]
    fn load_rejects_half_an_identity() {
        let config = TlsConfig::new().client_certificate("/etc/ssl/client.pem");
        let err = config.load().unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
                if variable == "exporter.tls.client_certificate"));
        let config = TlsConfig::new().client_key("/etc/ssl/client-key.pem");
        assert!(config.load().is_err());
    }

    #[test]
    fn load_rejects_missing_file_without_leaking_contents() {
        let config = TlsConfig::new().ca_certificate("/nonexistent/ca.pem");
        let err = config.load().unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
                if variable == "exporter.tls.ca_certificate"));
        assert!(err.to_string().contains("/nonexistent/ca.pem"));
    }

    #[test]
    fn load_rejects_ca_file_without_a_certificate_block() {
        let path =
            std::env::temp_dir().join(format!("spectro-test-ca-nocert-{}.pem", std::process::id()));
        std::fs::write(&path, "not a pem").unwrap();
        let config = TlsConfig::new().ca_certificate(&path);
        let err = config.load().unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { variable, .. }
                if variable == "exporter.tls.ca_certificate"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn loaded_tls_debug_never_prints_key_material() {
        let loaded = LoadedTls {
            ca_pem: Some(b"ca".to_vec()),
            client_cert_pem: Some(b"cert".to_vec()),
            client_key_pem: Some(b"super-secret-key".to_vec()),
            insecure_skip_verify: false,
        };
        let debug = format!("{loaded:?}");
        assert!(!debug.contains("super-secret-key"));
        assert!(debug.contains("client_key_pem"));
    }
}

//! End-to-end TLS test against `openssl s_server`.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. Certificates are
//! generated in-test with the `openssl` CLI (present on CI's
//! ubuntu-latest runners and the dev VM); the test CA signs a server
//! certificate with `IP:127.0.0.1` in its SAN, and spectro is configured to
//! trust that CA — so the TLS handshake only succeeds if spectro's custom-CA
//! wiring works.
//!
//! The fake server is plain `openssl s_server`: it prints every request
//! it receives over TLS but never sends an HTTP response, so each export
//! times out (1 s timeout, retries disabled) and `flush()` reports the
//! failure. The proof is the server's stdout: it must contain all three
//! `POST /v1/<signal>` requests with the rotating bearer token. If the
//! handshake failed, nothing would arrive.
//!
//! What is NOT tested here: mTLS against a live server (the client
//! identity is covered by build tests only — `s_server` would need
//! `-Verify`, and asserting on its output adds little beyond the
//! construction tests), and gRPC TLS (no gRPC fake server exists in
//! this repo).

#![cfg(all(feature = "traces", feature = "logs", feature = "metrics", feature = "otlp-http"))]

use std::fs::File;
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use spectro::config::exporter::RetryPolicy;
use spectro::config::tls::TlsConfig;
use spectro::{Config, Exporter};

/// Run an `openssl` command, returning a readable error on failure.
fn openssl(dir: &PathBuf, args: &[&str]) -> Result<(), String> {
    let output = Command::new("openssl")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("openssl CLI must be installed for this test: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "openssl {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// Pick a free loopback port by binding `:0` and releasing it.
fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

/// Wait until something accepts TCP connections on the port.
fn wait_for_listener(port: u16) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Generate a test CA and a server certificate (SAN `IP:127.0.0.1`) in
/// `dir`; returns the CA certificate path.
fn generate_test_certs(dir: &PathBuf) -> Result<PathBuf, String> {
    std::fs::write(dir.join("ext.cnf"), "[v3_req]\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n")
        .map_err(|e| format!("write ext file: {e}"))?;
    openssl(
        dir,
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            "ca-key.pem",
            "-out",
            "ca-cert.pem",
            "-days",
            "2",
            "-nodes",
            "-subj",
            "/CN=spectro-test-ca",
        ],
    )?;
    openssl(
        dir,
        &[
            "req",
            "-newkey",
            "rsa:2048",
            "-keyout",
            "server-key.pem",
            "-out",
            "server.csr",
            "-nodes",
            "-subj",
            "/CN=localhost",
        ],
    )?;
    openssl(
        dir,
        &[
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca-cert.pem",
            "-CAkey",
            "ca-key.pem",
            "-CAcreateserial",
            "-out",
            "server-cert.pem",
            "-days",
            "2",
            "-extensions",
            "v3_req",
            "-extfile",
            "ext.cnf",
        ],
    )?;
    Ok(dir.join("ca-cert.pem"))
}

/// Start plain `openssl s_server` on `port`, logging what it receives to
/// `log_path`.
///
/// Plain `s_server` forwards stdin to the TLS socket and shuts the
/// connection down when stdin hits EOF, so its stdin is kept open
/// (piped, never written to) for the whole test. stdout goes to a file
/// via stdbuf line-buffering so the received requests are readable even
/// after the server is killed.
fn start_tls_server(dir: &PathBuf, port: u16, log_path: &PathBuf) -> std::io::Result<Child> {
    let log_file = File::create(log_path)?;
    Command::new("stdbuf")
        .args(["-oL", "openssl", "s_server", "-accept"])
        .arg(format!("127.0.0.1:{port}"))
        .args(["-cert", "server-cert.pem", "-key", "server-key.pem", "-CAfile", "ca-cert.pem"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::null())
        .spawn()
}

#[tracing::instrument]
fn work() {
    tracing::info!("hello from a span");
}

#[test]
fn https_with_custom_ca_reaches_fake_collector() {
    let dir = std::env::temp_dir().join(format!("spectro-tls-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let ca_cert = generate_test_certs(&dir).expect("generate test certificates");

    let port = free_port().expect("pick a free port");
    let server_log = dir.join("s_server.out");
    let mut server = start_tls_server(&dir, port, &server_log).expect("spawn openssl s_server");
    assert!(wait_for_listener(port), "s_server never started listening on {port}");

    let mut guard = Config::builder()
        .service_name("tls-http-test")
        .exporter(
            Exporter::builder()
                .endpoint(format!("https://127.0.0.1:{port}"))
                .tls(TlsConfig::new().ca_certificate(&ca_cert))
                .bearer_token_callback(|| Some("tls-test-token".to_string()))
                .timeout(Duration::from_secs(1))
                .retry_policy(RetryPolicy::disabled())
                .build(),
        )
        .init()
        .expect("init with https endpoint succeeds");

    work();
    log::info!("hello from the log crate");
    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    // The fake server never answers, so every export times out and
    // flush reports the failure. That is expected here: the proof is
    // the server log, checked below.
    assert!(guard.flush().is_err(), "flush must report the timed-out exports");

    let _ = server.kill();
    let _ = server.wait();
    let received = std::fs::read_to_string(&server_log).expect("read server log");
    for signal in ["traces", "logs", "metrics"] {
        assert!(
            received.contains(&format!("POST /v1/{signal} HTTP/1.1")),
            "server never received POST /v1/{signal}; log:\n{received}"
        );
    }
    // "tls-test-token" is a test-only dummy value, not a real credential:
    // asserting the full header proves the callback's token (not just any
    // Authorization header) arrived over TLS. reqwest writes header names
    // lowercase, so match case-insensitively.
    assert!(
        received.to_lowercase().contains("authorization: bearer tls-test-token"),
        "server never received the bearer token; log:\n{received}"
    );

    // Shutdown re-attempts the metrics export, which times out against the
    // never-answering server exactly like flush did; the error is expected
    // here and is not a failure of the TLS setup under test.
    let _ = guard.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

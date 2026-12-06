//! End-to-end auth test against a fake OTLP/HTTP collector.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. The fake collector
//! records every request's path and `Authorization` header, and answers
//! 429 with `Retry-After: 0` — always for `/v1/traces`, once for
//! `/v1/logs` and `/v1/metrics` — so the test proves three things at
//! once:
//!
//! * the rotating-token callback is invoked on every export attempt (each
//!   request carries a distinct `Bearer token-N`),
//! * the SDK retries throttled exports (logs and metrics arrive on the
//!   second attempt),
//! * the configured retry policy is honoured: with `max_retries(1)` the
//!   always-throttled traces export makes exactly 2 attempts, not the
//!   default policy's 4, and its failure surfaces from `flush()`.
//!
//! What is NOT tested here: TLS (see `tests/tls_http.rs`), and gRPC
//! rotation (the interceptor path is covered by build tests only — no
//! gRPC fake collector exists in this repo).

#![cfg(all(feature = "traces", feature = "logs", feature = "metrics", feature = "otlp-http"))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use spectro::config::exporter::RetryPolicy;
use spectro::{Config, Exporter};

/// One recorded request: its path and its `Authorization` header, if any.
type RequestLog = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Accept connections forever, handing each to a thread that answers.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, log: RequestLog) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let log = Arc::clone(&log);
                thread::spawn(move || handle(stream, log));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request, record it, and answer 429 or 200 by path.
///
/// `/v1/traces` is always throttled; the other signals are throttled
/// once, then accepted — so a retrying exporter eventually succeeds
/// for logs and metrics but exhausts its retries for traces.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, log: RequestLog) {
    let mut reader = BufReader::new(stream);
    let mut content_length = 0usize;
    let mut path = String::new();
    let mut authorization: Option<String> = None;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if path.is_empty() {
                    // Request line: `POST /v1/traces HTTP/1.1`.
                    if let Some(request_path) = line.split_whitespace().nth(1) {
                        path = request_path.to_string();
                    }
                }
                // Header names arrive lowercase from reqwest/hyper, so
                // match them case-insensitively.
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = value.trim().parse().unwrap_or(0);
                    } else if name.eq_ignore_ascii_case("authorization") {
                        authorization = Some(value.trim().to_string());
                    }
                }
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let Ok(mut log) = log.lock() else {
        return;
    };
    log.push((path.clone(), authorization));
    let attempts = log.iter().filter(|(logged_path, _)| logged_path == &path).count();
    drop(log);
    // Traces is throttled forever; the other signals succeed after the
    // first throttle, so one retry is enough for them.
    let throttled = path == "/v1/traces" || attempts == 1;
    let response = if throttled {
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\n\r\n"
    } else {
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
    };
    let _ = reader.get_mut().write_all(response.as_bytes());
    let _ = reader.get_mut().flush();
}

#[tracing::instrument]
fn work() {
    tracing::info!("hello from a span");
}

#[test]
fn rotating_token_and_retry_against_fake_collector() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let log: RequestLog = Arc::new(Mutex::new(Vec::new()));
    let server_log = Arc::clone(&log);
    thread::spawn(move || serve(listener, server_log));

    // A fresh token on every call: the counter makes each token unique,
    // so distinct tokens in the log prove per-request invocation.
    let calls = Arc::new(AtomicUsize::new(0));
    let callback_calls = Arc::clone(&calls);
    let mut guard = Config::builder()
        .service_name("auth-tls-test")
        .exporter(
            Exporter::builder()
                .endpoint(format!("http://127.0.0.1:{port}"))
                .bearer_token_callback(move || {
                    Some(format!("token-{}", callback_calls.fetch_add(1, Ordering::SeqCst)))
                })
                .retry_policy(RetryPolicy::recommended().with_max_retries(1))
                .build(),
        )
        .init()
        .expect("init with endpoint succeeds");

    work();
    log::info!("hello from the log crate");
    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    // Traces exhausts its single retry against the always-throttled
    // endpoint, so flush reports the failure; logs and metrics succeed
    // on their retry.
    assert!(guard.flush().is_err(), "flush must report the failed traces export");

    // Wait for all attempts to arrive: traces 2, logs 2, metrics 2.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let count = log.lock().expect("request log lock").len();
        if count >= 6 || std::time::Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let requests = log.lock().expect("request log lock").clone();
    let mut per_path: HashMap<&str, usize> = HashMap::new();
    for (path, _) in &requests {
        *per_path.entry(path.as_str()).or_default() += 1;
    }
    assert_eq!(requests.len(), 6, "expected 6 requests, got {requests:?}");
    assert_eq!(per_path.get("/v1/traces"), Some(&2), "traces must attempt twice");
    assert_eq!(per_path.get("/v1/logs"), Some(&2), "logs must attempt twice");
    assert_eq!(per_path.get("/v1/metrics"), Some(&2), "metrics must attempt twice");

    // Every request carried a fresh token: 6 requests, 6 distinct tokens.
    let mut tokens: Vec<&str> = requests
        .iter()
        .map(|(_, authorization)| {
            authorization
                .as_deref()
                .expect("every request must carry an Authorization header")
                .strip_prefix("Bearer token-")
                .expect("Authorization must be a Bearer token from the callback")
        })
        .collect();
    tokens.sort_unstable();
    tokens.dedup();
    assert_eq!(tokens.len(), 6, "each attempt must carry a distinct token");

    guard.shutdown().expect("shutdown succeeds");
}

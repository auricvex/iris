//! Per-signal endpoint gating, mixed case: a global endpoint plus a
//! logs override. Traces and metrics go to the global endpoint, logs go
//! to their own endpoint.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process.

#![cfg(all(feature = "traces", feature = "logs", feature = "metrics", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use spectro::{Config, Exporter, LogsConfig};

/// Counts of POSTs per OTLP signal path.
#[derive(Default)]
struct Counts {
    traces: AtomicUsize,
    logs: AtomicUsize,
    metrics: AtomicUsize,
}

/// Accept connections forever, handing each to a thread that answers 200.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, counts: Arc<Counts>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let counts = Arc::clone(&counts);
                thread::spawn(move || handle(stream, counts));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request, count it by path, answer 200.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, counts: Arc<Counts>) {
    let mut reader = BufReader::new(stream);
    let mut content_length = 0usize;
    let mut path = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if path.is_empty() && line.starts_with("POST ") {
                    path = line.trim().to_string();
                }
                if let Some(value) = line.strip_prefix("Content-Length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    match path.as_str() {
        "POST /v1/traces HTTP/1.1" => {
            counts.traces.fetch_add(1, Ordering::SeqCst);
        }
        "POST /v1/logs HTTP/1.1" => {
            counts.logs.fetch_add(1, Ordering::SeqCst);
        }
        "POST /v1/metrics HTTP/1.1" => {
            counts.metrics.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
    let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let _ = reader.get_mut().flush();
}

#[tracing::instrument]
fn work() {
    tracing::info!("hello from a span");
}

#[test]
fn global_endpoint_with_logs_override_routes_each_signal() {
    let global_listener = TcpListener::bind("127.0.0.1:0").expect("bind global collector");
    let global_port = global_listener.local_addr().expect("local addr").port();
    let global_counts = Arc::new(Counts::default());
    let server_global = Arc::clone(&global_counts);
    thread::spawn(move || serve(global_listener, server_global));

    let logs_listener = TcpListener::bind("127.0.0.1:0").expect("bind logs collector");
    let logs_port = logs_listener.local_addr().expect("local addr").port();
    let logs_counts = Arc::new(Counts::default());
    let server_logs = Arc::clone(&logs_counts);
    thread::spawn(move || serve(logs_listener, server_logs));

    let mut guard = Config::builder()
        .service_name("per-signal-mixed-test")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{global_port}")).build())
        .logs(
            LogsConfig::builder()
                .exporter(
                    Exporter::builder().endpoint(format!("http://127.0.0.1:{logs_port}")).build(),
                )
                .build(),
        )
        .init()
        .expect("init with a global endpoint and a logs override succeeds");

    assert!(guard.metrics().is_some());

    work();
    log::info!("hello from the log crate");
    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    guard.flush().expect("flush succeeds");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while (global_counts.traces.load(Ordering::SeqCst) < 1
        || global_counts.metrics.load(Ordering::SeqCst) < 1
        || logs_counts.logs.load(Ordering::SeqCst) < 1)
        && std::time::Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(50));
    }
    // Give stray requests a chance to arrive, then assert exact routing.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        global_counts.traces.load(Ordering::SeqCst),
        1,
        "traces must go to the global endpoint"
    );
    assert_eq!(
        global_counts.metrics.load(Ordering::SeqCst),
        1,
        "metrics must go to the global endpoint"
    );
    assert_eq!(
        global_counts.logs.load(Ordering::SeqCst),
        0,
        "logs must not go to the global endpoint"
    );
    assert_eq!(logs_counts.logs.load(Ordering::SeqCst), 1, "logs must go to their own endpoint");
    assert_eq!(
        logs_counts.traces.load(Ordering::SeqCst),
        0,
        "no traces request must reach the logs collector"
    );
    assert_eq!(
        logs_counts.metrics.load(Ordering::SeqCst),
        0,
        "no metrics request must reach the logs collector"
    );

    guard.shutdown().expect("shutdown succeeds");
}

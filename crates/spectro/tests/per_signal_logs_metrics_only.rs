//! Per-signal endpoint gating: logs and metrics endpoints on their own
//! export those signals, with no global endpoint and no traces endpoint.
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

use spectro::{Config, Exporter, LogsConfig, MetricsConfig};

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
fn logs_and_metrics_endpoints_export_without_global_endpoint() {
    let logs_listener = TcpListener::bind("127.0.0.1:0").expect("bind logs collector");
    let logs_port = logs_listener.local_addr().expect("local addr").port();
    let logs_counts = Arc::new(Counts::default());
    let server_logs = Arc::clone(&logs_counts);
    thread::spawn(move || serve(logs_listener, server_logs));

    let metrics_listener = TcpListener::bind("127.0.0.1:0").expect("bind metrics collector");
    let metrics_port = metrics_listener.local_addr().expect("local addr").port();
    let metrics_counts = Arc::new(Counts::default());
    let server_metrics = Arc::clone(&metrics_counts);
    thread::spawn(move || serve(metrics_listener, server_metrics));

    let mut guard = Config::builder()
        .service_name("per-signal-logs-metrics-test")
        .logs(
            LogsConfig::builder()
                .exporter(
                    Exporter::builder().endpoint(format!("http://127.0.0.1:{logs_port}")).build(),
                )
                .build(),
        )
        .metrics(
            MetricsConfig::builder()
                .exporter(
                    Exporter::builder()
                        .endpoint(format!("http://127.0.0.1:{metrics_port}"))
                        .build(),
                )
                .build(),
        )
        .init()
        .expect("init with logs and metrics endpoints succeeds");

    assert!(guard.metrics().is_some());

    work();
    log::info!("hello from the log crate");
    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    guard.flush().expect("flush succeeds");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while (logs_counts.logs.load(Ordering::SeqCst) < 1
        || metrics_counts.metrics.load(Ordering::SeqCst) < 1)
        && std::time::Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(50));
    }
    // Give traces a chance to (incorrectly) export, then assert.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        logs_counts.logs.load(Ordering::SeqCst),
        1,
        "logs must export to their own endpoint"
    );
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
    assert_eq!(
        metrics_counts.metrics.load(Ordering::SeqCst),
        1,
        "metrics must export to their own endpoint"
    );
    assert_eq!(
        metrics_counts.traces.load(Ordering::SeqCst),
        0,
        "no traces request must reach the metrics collector"
    );
    assert_eq!(
        metrics_counts.logs.load(Ordering::SeqCst),
        0,
        "no logs request must reach the metrics collector"
    );

    guard.shutdown().expect("shutdown succeeds");
}

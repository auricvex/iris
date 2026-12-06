//! Default export intervals end to end against a fake OTLP/HTTP collector.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. The fake collector
//! counts metrics POSTs; with nothing configured the spec default metrics
//! export interval is 60 s, so no metrics request may arrive within the
//! first 2 s even though a counter was recorded.
//!
//! This pins the 60 s default behaviourally. The unit tests in `tracing`
//! and `logs` pin the BSP/BLRP defaults exactly, and the metrics export
//! timeout (spec default 30 s) has no knob on the thread-based periodic
//! reader, so it is documented, not tested.

#![cfg(all(feature = "metrics", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use spectro::{Config, Exporter};

/// Accept connections forever, handing each to a thread that answers 200.
///
/// Values are passed by value on purpose: they are moved into spawned
/// threads, so borrowing them would not live long enough.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, metrics_requests: Arc<AtomicUsize>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let metrics_requests = Arc::clone(&metrics_requests);
                thread::spawn(move || handle(stream, metrics_requests));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request (headers + body), count it if it is a metrics
/// export, answer 200.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, metrics_requests: Arc<AtomicUsize>) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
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
    if request_line.contains("/v1/metrics") {
        metrics_requests.fetch_add(1, Ordering::SeqCst);
    }
    let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let _ = reader.get_mut().flush();
}

#[test]
fn default_metrics_interval_is_sixty_seconds() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let metrics_requests = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&metrics_requests);
    thread::spawn(move || serve(listener, server_count));

    let mut guard = Config::builder()
        .service_name("batching-defaults-test")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
        .init()
        .expect("init with endpoint succeeds");

    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    // No flush here on purpose: flush forces an export. With the default
    // 60 s interval the periodic reader must not export on its own
    // within 2 s. (Traces and logs may export on their own schedules;
    // only metrics requests are counted.)
    thread::sleep(Duration::from_secs(2));
    assert_eq!(
        metrics_requests.load(Ordering::SeqCst),
        0,
        "no metrics export may arrive within 2 s of init with the default 60 s interval"
    );

    guard.shutdown().expect("shutdown succeeds");
}

//! End-to-end init test against a fake OTLP/HTTP collector.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. The fake collector is a
//! minimal HTTP server that counts POSTs and always answers 200; after a
//! flush, one request per signal must have arrived.

#![cfg(all(feature = "traces", feature = "logs", feature = "metrics", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use spectro::{Config, Exporter};

/// Accept connections forever, handing each to a thread that answers 200.
// Values are passed by value on purpose: they are moved into spawned
// threads, so borrowing them would not live long enough.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, count: Arc<AtomicUsize>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let count = Arc::clone(&count);
                thread::spawn(move || handle(stream, count));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request (headers + body), count it, answer 200.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, count: Arc<AtomicUsize>) {
    let mut reader = BufReader::new(stream);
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
    count.fetch_add(1, Ordering::SeqCst);
    let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let _ = reader.get_mut().flush();
}

#[tracing::instrument]
fn work() {
    tracing::info!("hello from a span");
}

#[test]
fn init_exports_to_fake_collector() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let count = Arc::new(AtomicUsize::new(0));
    let server_count = Arc::clone(&count);
    thread::spawn(move || serve(listener, server_count));

    let mut guard = Config::builder()
        .service_name("init-otlp-test")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
        .init()
        .expect("init with endpoint succeeds");

    assert_eq!(guard.service_name(), "init-otlp-test");
    assert!(guard.metrics().is_some());

    work();
    log::info!("hello from the log crate");
    if let Some(metrics) = guard.metrics() {
        metrics.counter("test_counter_total").add(1, &[]);
    }

    guard.flush().expect("flush succeeds");

    // Flush waits for export, but count the requests defensively.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while count.load(Ordering::SeqCst) < 3 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "expected exactly 3 OTLP requests (traces, logs, metrics)"
    );

    guard.shutdown().expect("shutdown succeeds");
}

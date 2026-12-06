//! Semconv middleware tests through the public API.
//!
//! One init test only: the global subscriber can only be initialized once
//! per process, and each test file is its own process. The fake collector
//! is a minimal HTTP server that stores request bodies; after a flush, the
//! OTLP protobuf bodies must contain the HTTP server span attributes and
//! the `http.server.request.duration` histogram under their stable
//! semantic-convention names — and must not contain a URL.

#![cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use spectro::semconv::{HttpServerExchange, http_server_span, record_http_server_exchange};
use spectro::{Config, Exporter};

/// Accept connections forever, handing each to a thread that answers 200.
// Values are passed by value on purpose: they are moved into spawned
// threads, so borrowing them would not live long enough.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, bodies: Arc<Mutex<Vec<Vec<u8>>>>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let bodies = Arc::clone(&bodies);
                thread::spawn(move || handle(stream, bodies));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request (headers + body), store it, answer 200.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, bodies: Arc<Mutex<Vec<Vec<u8>>>>) {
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
                // Header names arrive lowercase (hyper writes them that
                // way), so match case-insensitively.
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    bodies.lock().unwrap_or_else(PoisonError::into_inner).push(body);
    let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let _ = reader.get_mut().flush();
}

/// Whether `body` contains `needle` as a byte substring.
fn contains(body: &[u8], needle: &[u8]) -> bool {
    body.windows(needle.len()).any(|window| window == needle)
}

#[test]
fn semconv_exchange_exports_span_and_duration() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let server_bodies = Arc::clone(&bodies);
    thread::spawn(move || serve(listener, server_bodies));

    let mut guard = Config::builder()
        .service_name("semconv-test")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
        .init()
        .expect("init with endpoint succeeds");

    let metrics = guard.metrics().expect("metrics enabled");

    // A successful exchange, recorded as a span plus a duration measurement.
    let ok = HttpServerExchange::new("GET", "/users/{id}", 200, Duration::from_millis(42))
        .with_scheme("https")
        .with_server_address("127.0.0.1")
        .with_server_port(8080)
        .with_client_address("10.0.0.7")
        .with_protocol_name("http")
        .with_protocol_version("1.1");
    let span = record_http_server_exchange(metrics, &ok);
    drop(span);

    // A failed exchange: the error type lands on both the span and the
    // histogram, so failures are sliceable without a new label.
    let failed = HttpServerExchange::new("POST", "/orders", 500, Duration::from_millis(250))
        .with_scheme("https")
        .with_error_type("internal");
    let span = record_http_server_exchange(metrics, &failed);
    drop(span);

    // The span-only entry point: no histogram, same attributes.
    let purged = HttpServerExchange::new("DELETE", "/cache", 204, Duration::from_millis(3));
    let span = http_server_span(&purged);
    drop(span);

    guard.flush().expect("flush succeeds");

    // Flush waits for export, but wait for the bodies defensively.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let found = {
            let bodies = bodies.lock().expect("bodies lock");
            bodies.iter().any(|body| contains(body, b"http.server.request.duration"))
                && bodies.iter().any(|body| contains(body, b"http.route"))
        };
        if found || std::time::Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    // Clone the bodies out and release the lock before asserting:
    // shutdown triggers another export, and its handler needs the lock.
    let bodies: Vec<Vec<u8>> = bodies.lock().expect("bodies lock").clone();
    let any = |needle: &[u8]| bodies.iter().any(|body| contains(body, needle));

    assert!(any(b"http.server.request.duration"), "duration histogram exported");
    assert!(any(b"http.route"), "http.route attribute exported");
    assert!(any(b"/users/{id}"), "route pattern (not a URL) exported");
    assert!(any(b"http.request.method"), "http.request.method attribute exported");
    assert!(any(b"http.response.status_code"), "status code attribute exported");
    assert!(any(b"url.scheme"), "url.scheme attribute exported");
    assert!(any(b"https"), "scheme value exported");
    assert!(any(b"server.address"), "server.address attribute exported");
    assert!(any(b"127.0.0.1"), "server address value exported");
    assert!(any(b"client.address"), "client.address attribute exported");
    assert!(any(b"network.protocol.name"), "protocol name attribute exported");
    assert!(any(b"network.protocol.version"), "protocol version attribute exported");
    assert!(any(b"error.type"), "error.type attribute exported");
    assert!(any(b"internal"), "error type value exported");
    assert!(!any(b"url.path"), "no URL path is ever recorded — the route pattern is the label");

    guard.shutdown().expect("shutdown succeeds");
}

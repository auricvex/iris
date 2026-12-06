//! End-to-end metrics test against a fake OTLP/HTTP collector.
//!
//! One init test only: the global subscriber can only be initialized once
//! per process, and each test file is its own process. The fake collector
//! is a minimal HTTP server that stores request bodies; after a flush,
//! the bodies must contain the renamed metric, the overflow marker, the
//! observable and bound instruments, and the bridge metrics.

#![cfg(all(feature = "metrics", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use opentelemetry::KeyValue;
use spectro::{Config, Exporter, MetricsConfig, View};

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
fn metrics_config_with_views_builds() {
    let config = Config::builder()
        .service_name("metrics-config-test")
        .metrics(
            MetricsConfig::builder()
                .export_interval(Duration::from_secs(15))
                .cardinality_limit(100)
                .view(View::new().name("a").cardinality_limit(10))
                .view(View::new().name("b").rename("c").attribute_keys(&["route"]))
                .build(),
        )
        .build();
    assert!(config.is_ok(), "config with views builds");
}

#[test]
fn init_rejects_invalid_view() {
    let error = Config::builder()
        .service_name("metrics-invalid-view")
        .exporter(Exporter::builder().endpoint("http://127.0.0.1:9").build())
        .metrics(
            MetricsConfig::builder().view(View::new().name("bad").cardinality_limit(0)).build(),
        )
        .init()
        .expect_err("zero cardinality limit fails init");
    assert!(error.to_string().contains("metrics view"));
}

#[test]
fn init_exports_metrics_with_views_and_bridge() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let server_bodies = Arc::clone(&bodies);
    thread::spawn(move || serve(listener, server_bodies));

    let mut guard = Config::builder()
        .service_name("metrics-test")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
        .metrics(
            MetricsConfig::builder()
                .view(
                    View::new()
                        .name("requests_total")
                        .rename("requests_renamed")
                        .attribute_keys(&["route"]),
                )
                .view(View::new().name("limited_counter").cardinality_limit(2))
                .build(),
        )
        .init()
        .expect("init with endpoint succeeds");

    let metrics = guard.metrics().expect("metrics enabled");

    // Renamed + allowlisted counter.
    metrics
        .counter("requests_total")
        .add(1, &[KeyValue::new("route", "/api"), KeyValue::new("method", "GET")]);
    // Cardinality-limited counter: three ids, limit two.
    let limited = metrics.counter("limited_counter");
    limited.add(1, &[KeyValue::new("id", "a")]);
    limited.add(1, &[KeyValue::new("id", "b")]);
    limited.add(1, &[KeyValue::new("id", "c")]);
    // Observable counter.
    let _observed =
        metrics.observable_counter("observed_total", |observer| observer.observe(9, &[]));
    // Described histogram (unit `s`).
    metrics
        .histogram_builder("request_duration")
        .with_unit("s")
        .with_description("Duration of HTTP server requests")
        .build()
        .record(0.05, &[]);
    // Bound counter on a hot path.
    let bound = metrics.bound_counter("bound_requests", vec![KeyValue::new("route", "/api")]);
    bound.add(2);
    // metrics-crate bridge, installed globally.
    metrics.install_metrics_recorder().expect("recorder installs");
    metrics::counter!("bridge_requests", "route" => "/api").increment(4);
    metrics::gauge!("bridge_temperature").set(20.0);
    metrics::histogram!("bridge_latency").record(0.1);

    guard.flush().expect("flush succeeds");

    // Flush waits for export, but wait for the bodies defensively.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let found = {
            let bodies = bodies.lock().expect("bodies lock");
            bodies.iter().any(|body| contains(body, b"requests_renamed"))
                && bodies.iter().any(|body| contains(body, b"otel.metric.overflow"))
        };
        if found || std::time::Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    // Clone the bodies out and release the lock before asserting:
    // shutdown triggers another export, and its handler needs the lock.
    let bodies: Vec<Vec<u8>> = bodies.lock().expect("bodies lock").clone();
    assert!(
        bodies.iter().any(|body| contains(body, b"requests_renamed")),
        "renamed metric exported"
    );
    assert!(
        !bodies.iter().any(|body| contains(body, b"requests_total")),
        "original name not exported"
    );
    assert!(
        bodies.iter().any(|body| contains(body, b"otel.metric.overflow")),
        "overflow point exported"
    );
    assert!(bodies.iter().any(|body| contains(body, b"observed_total")), "observable exported");
    assert!(
        bodies.iter().any(|body| contains(body, b"request_duration")),
        "described histogram exported"
    );
    assert!(bodies.iter().any(|body| contains(body, b"bound_requests")), "bound counter exported");
    assert!(
        bodies.iter().any(|body| contains(body, b"bridge_requests")),
        "bridge counter exported"
    );
    assert!(
        bodies.iter().any(|body| contains(body, b"bridge_temperature")),
        "bridge gauge exported"
    );
    assert!(
        bodies.iter().any(|body| contains(body, b"bridge_latency")),
        "bridge histogram exported"
    );
    assert!(!bodies.iter().any(|body| contains(body, b"method")), "dropped attribute not exported");

    guard.shutdown().expect("shutdown succeeds");
}

//! Conformance probe: emits one startup trace, one counter, and one log
//! marker to an OTLP collector, then serves HTTP until its run time
//! elapses, honouring an injected `traceparent` on every request.
//!
//! This is the binary the conformance smoke test (`conformance/smoke-test.sh`)
//! runs against a real Collector. It is also a runnable example of the
//! semconv middleware: every request is recorded with
//! [`spectro::semconv::record_http_server_exchange`].
//!
//! Run with `cargo run -p spectro --example conformance`. Environment:
//! `OTEL_EXPORTER_OTLP_ENDPOINT` (default `http://127.0.0.1:4318`),
//! `CONFORMANCE_PORT` (default `8080`), `CONFORMANCE_RUN_ID` (default
//! `local`), `CONFORMANCE_RUN_SECONDS` (default `30`).
//!
//! The probe needs the `traces`, `metrics`, and `otlp-http` features;
//! without them it is a no-op that exits successfully.

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::collections::HashMap;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::env;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::io::{BufRead, BufReader, Write};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::net::{TcpListener, TcpStream};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::time::{Duration, Instant};

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use opentelemetry::KeyValue;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::Context;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::global;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::propagation::Extractor;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::trace::TraceContextExt;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::semconv::HttpServerExchange;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::semconv::record_http_server_exchange;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::{Config, Exporter};

/// Request headers as a propagator carrier (names lower-cased on parse).
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
struct HeaderMap<'a>(&'a HashMap<String, String>);

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
impl Extractor for HeaderMap<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }
}

/// Read the request line and headers from one connection.
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn read_request(stream: &TcpStream) -> Option<(String, HashMap<String, String>)> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
                }
            }
        }
    }
    Some((request_line, headers))
}

/// Handle one HTTP request: extract the injected context, record the
/// exchange as a child of it, answer 200. Returns the trace id of the
/// extracted context (`None` when the request could not be read).
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn handle(mut stream: TcpStream, metrics: &spectro::Metrics) -> Option<String> {
    let start = Instant::now();
    let (request_line, headers) = read_request(&stream)?;
    let method = request_line.split_whitespace().next().unwrap_or("GET").to_string();

    let cx = global::get_text_map_propagator(|propagator| propagator.extract(&HeaderMap(&headers)));
    let trace_id = cx.span().span_context().trace_id().to_string();
    let _attached = cx.attach();

    let exchange = HttpServerExchange::new(method, "/conformance", 200, start.elapsed());
    let span = record_http_server_exchange(metrics, &exchange);
    drop(span);

    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
    let _ = stream.flush();
    Some(trace_id)
}

/// Initialize spectro, emit the startup telemetry, serve until the deadline,
/// shut down.
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
#[allow(clippy::print_stdout)]
fn main() -> Result<(), spectro::Error> {
    let endpoint = env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:4318".to_string());
    let port: u16 =
        env::var("CONFORMANCE_PORT").ok().and_then(|value| value.parse().ok()).unwrap_or(8080);
    let run_id = env::var("CONFORMANCE_RUN_ID").unwrap_or_else(|_| "local".to_string());
    let run_seconds: u64 =
        env::var("CONFORMANCE_RUN_SECONDS").ok().and_then(|value| value.parse().ok()).unwrap_or(30);

    let mut guard = Config::builder()
        .service_name("spectro-conformance")
        .exporter(Exporter::builder().endpoint(endpoint).build())
        .console_output(false)
        .init()?;
    let Some(metrics) = guard.metrics().cloned() else {
        return Err(spectro::Error::initialization("metrics are not enabled"));
    };

    // Startup telemetry: one server exchange, one counter, one log marker,
    // all carrying the run id so the smoke test can find them.
    let startup = HttpServerExchange::new("GET", "/startup", 200, Duration::from_millis(15));
    let span = record_http_server_exchange(&metrics, &startup);
    // Entering the span activates its OpenTelemetry context, so the
    // trace id can be read back and printed for the smoke test.
    let startup_trace_id = {
        let _entered = span.enter();
        Context::current().span().span_context().trace_id().to_string()
    };
    println!("startup trace_id={startup_trace_id}");
    drop(span);
    metrics
        .counter("spectro_conformance_requests_total")
        .add(1, &[KeyValue::new("run_id", run_id.clone())]);
    tracing::info!("spectro-conformance-marker run_id={run_id}");
    guard.flush()?;

    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|error| {
        spectro::Error::initialization(format!("bind conformance listener: {error}"))
    })?;
    listener.set_nonblocking(true).map_err(|error| {
        spectro::Error::initialization(format!("nonblocking listener: {error}"))
    })?;
    println!("ready port={port} run_id={run_id}");
    let _ = std::io::stdout().flush();

    let deadline = Instant::now() + Duration::from_secs(run_seconds);
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(trace_id) = handle(stream, &metrics) {
                    println!("handled trace_id={trace_id}");
                }
            }
            Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }

    guard.shutdown()?;
    println!("done run_id={run_id}");
    Ok(())
}

/// Without the traces, metrics, and otlp-http features there is nothing
/// to probe, so the example is a no-op.
#[cfg(not(all(feature = "traces", feature = "metrics", feature = "otlp-http")))]
fn main() -> Result<(), spectro::Error> {
    Ok(())
}

//! Criterion benchmarks for the hot paths: span creation (sampled and
//! unsampled), span events, metric recording (plain and bound), log
//! emission, and the semconv exchange recorder.
//!
//! The benches run against a real spectro init: an in-process discard HTTP
//! server stands in for the Collector, so export succeeds on the SDK's
//! batch threads instead of failing or printing to stdout. Console output
//! is disabled (`.console_output(false)`), so the numbers are the cost of
//! the observability stack itself — span creation, queueing, aggregation
//! — not of formatting log lines for a terminal.
//!
//! Run with `cargo bench --bench hot_paths`. Criterion's default
//! `html_reports` feature is on, but gnuplot is not installed on the dev
//! VM, so the HTML reports ship without plots; the numbers in the
//! terminal output are unaffected.
//!
//! The benches need the `traces`, `metrics`, and `otlp-http` features —
//! without them there is no stack to measure, and the binary is a no-op.

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::hint::black_box;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::net::{TcpListener, TcpStream};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::sync::Arc;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::thread;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use std::time::Duration;

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use criterion::Criterion;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use opentelemetry::KeyValue;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::Context;
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::opentelemetry::trace::{
    SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState,
};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::semconv::{HttpServerExchange, record_http_server_exchange};
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
use spectro::{Config, Exporter};

/// A discard HTTP server: reads requests, answers 200, keeps nothing.
///
/// Returns the port, a stop flag, and the accept thread. The accept loop
/// polls so the flag is honoured promptly. `None` when the listener
/// cannot bind.
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn start_discard_server() -> Option<(u16, Arc<AtomicBool>, thread::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    listener.set_nonblocking(true).ok()?;
    let port = listener.local_addr().ok()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    thread::spawn(move || drain(stream));
                }
                Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return,
            }
        }
    });
    Some((port, stop, handle))
}

/// Read requests on one connection until it closes, answering 200 to each.
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn drain(stream: TcpStream) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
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
        if reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").is_err() {
            return;
        }
        if reader.get_mut().flush().is_err() {
            return;
        }
    }
}

#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn hot_paths(c: &mut Criterion) {
    // Setup failure skips the benches: there is no caller to report to,
    // and the lints forbid expect/panic here.
    let Some((port, stop, server)) = start_discard_server() else { return };
    let Ok(mut guard) = Config::builder()
        .service_name("spectro-bench")
        .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
        .console_output(false)
        .init()
    else {
        return;
    };
    let Some(metrics) = guard.metrics().cloned() else { return };

    let counter = metrics.counter("bench_counter");
    let bound_counter = metrics
        .bound_counter("bench_bound_counter", vec![KeyValue::new("http.route", "/users/{id}")]);
    let histogram = metrics.histogram("bench_histogram");
    let bound_histogram = metrics
        .bound_histogram("bench_bound_histogram", vec![KeyValue::new("http.route", "/users/{id}")]);

    {
        let mut group = c.benchmark_group("span");
        group.bench_function("create", |b| {
            b.iter(|| {
                let span = tracing::info_span!("bench.span", "key" = "value");
                let _entered = span.enter();
                black_box(&span);
            });
        });
        // Unsampled cost: a child of a non-sampled remote parent is dropped
        // by the default parent-based sampler, so the span is created but
        // never recorded or exported.
        group.bench_function("create_unsampled", |b| {
            let unsampled = Context::current().with_remote_span_context(SpanContext::new(
                TraceId::from(0x0000_0000_0000_004d_0000_0000_0000_0016_u128),
                SpanId::from(0x0000_0000_0001_7c29_u64),
                TraceFlags::NOT_SAMPLED,
                true,
                TraceState::default(),
            ));
            let _attached = unsampled.attach();
            b.iter(|| {
                let span = tracing::info_span!("bench.span", "key" = "value");
                let _entered = span.enter();
                black_box(&span);
            });
        });
        group.bench_function("event", |b| {
            b.iter(|| {
                let span = tracing::info_span!("bench.span");
                let _entered = span.enter();
                tracing::info!("bench event");
            });
        });
        group.finish();
    }

    {
        let mut group = c.benchmark_group("metrics");
        group.bench_function("counter_add", |b| {
            b.iter(|| counter.add(black_box(1), &[KeyValue::new("http.route", "/users/{id}")]));
        });
        group.bench_function("bound_counter_add", |b| b.iter(|| bound_counter.add(black_box(1))));
        group.bench_function("histogram_record", |b| {
            b.iter(|| {
                histogram.record(black_box(0.042), &[KeyValue::new("http.route", "/users/{id}")]);
            });
        });
        group.bench_function("bound_histogram_record", |b| {
            b.iter(|| bound_histogram.record(black_box(0.042)));
        });
        group.finish();
    }

    {
        let mut group = c.benchmark_group("logs");
        group.bench_function("emit", |b| b.iter(|| tracing::info!("bench log message")));
        group.finish();
    }

    let exchange = HttpServerExchange::new("GET", "/users/{id}", 200, Duration::from_millis(42))
        .with_scheme("https");
    {
        let mut group = c.benchmark_group("semconv");
        group.bench_function("exchange", |b| {
            b.iter(|| {
                let span = record_http_server_exchange(&metrics, &exchange);
                drop(span);
            });
        });
        group.finish();
    }

    // Shut down before stopping the discard server: shutdown flushes the
    // batch processors, and the exports need a live server to land on.
    let _ = guard.shutdown();
    stop.store(true, Ordering::Relaxed);
    let _ = server.join();
}

// The criterion_group!/criterion_main! macros expand to an undocumented
// pub fn, which the workspace missing_docs deny rejects, so the harness
// is written out by hand: same calls the macros make.
#[cfg(all(feature = "traces", feature = "metrics", feature = "otlp-http"))]
fn main() {
    let mut criterion = Criterion::default().configure_from_args();
    hot_paths(&mut criterion);
    Criterion::default().configure_from_args().final_summary();
}

/// Without the traces, metrics, and otlp-http features there is no stack
/// to measure, so the bench is a no-op.
#[cfg(not(all(feature = "traces", feature = "metrics", feature = "otlp-http")))]
fn main() {}

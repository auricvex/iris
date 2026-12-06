//! Shutdown hardening end to end: idempotent shutdown, first-error
//! reporting, and the SDK's shutdown drop events, against a fake
//! OTLP/HTTP collector.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. The fake collector
//! answers 500 for traces, so every trace export fails: the flush
//! reports the first (trace) export error, shutdown reports it too
//! (it flushes first — the SDK's `shutdown_with_timeout` discards the
//! final export's result, so without the flush the failure would be
//! silently swallowed), and the big flood overflows the trace/log
//! queues, so the SDK emits `BatchSpanProcessor.SpansDropped` /
//! `BatchLogProcessor.LogsDropped` at shutdown. Those events are
//! captured here through a `tracing` test subscriber — the only way the
//! drop totals surface: SDK 0.33.1 counts drops in private
//! `AtomicUsize`s and reports the total only as a `tracing` log event
//! at shutdown (see the `config::batch` module docs). There is no API
//! to read the count, so spectro does not invent one.
//!
//! Why the flood is big and the collector is slow: the SDK clamps the
//! batch size to the queue size (`min(max_export_batch_size,
//! max_queue_size)`), so with a tiny queue the worker exports eagerly
//! on the batch-size trigger and a flush finds an empty queue. With
//! the default 2048-deep queue, a 40-span flood stays queued (no
//! trigger, no timer) so the flush observes the failing export; and a
//! 5,000-span flood against a 500 ms collector overflows the queues,
//! so spans and logs drop and the SDK emits its shutdown drop events.
//!
//! The flood's own spans do NOT pin the shutdown error: the batch-size
//! trigger makes the workers export aggressively, and an export that
//! starts while spans are still arriving sweeps up the tail — in four
//! runs with three flood sizes the shutdown's flush always found empty
//! queues and returned `Ok`. The error is pinned instead by one probe
//! span and log, emitted after the workers go quiet (no collector
//! request completes for a full second — longer than one 500 ms export,
//! so no export is in flight to sweep the probe up) and immediately
//! shut down: the probe is guaranteed queued, and the shutdown's flush
//! exports it into the 500. A fixed sleep does NOT pin this: the drain
//! takes about 2.5 s in theory but overran a 3 s settle in one run in
//! four under load, so the wait observes the collector instead of
//! guessing.

#![cfg(all(feature = "traces", feature = "logs", feature = "metrics", feature = "otlp-http"))]

use std::fmt::Debug;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use spectro::{Config, Exporter, LogsConfig, MetricsConfig, TracingConfig};
use tracing_subscriber::Registry;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// One captured SDK drop event: which processor, and the total it reported.
#[derive(Debug, Clone)]
struct DropEvent {
    name: String,
    dropped_span_count: Option<u64>,
    dropped_logs_count: Option<u64>,
}

/// A `tracing` layer that records the SDK's shutdown drop events.
///
/// The SDK emits the event name both as the event's metadata name and
/// as a `name` field; either is accepted.
#[derive(Debug, Default)]
struct DropEvents {
    events: Arc<Mutex<Vec<DropEvent>>>,
}

/// The fields of one SDK drop event.
#[derive(Default)]
struct EventVisitor {
    name: Option<String>,
    dropped_span_count: Option<u64>,
    dropped_logs_count: Option<u64>,
}

impl tracing::field::Visit for EventVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "name" {
            self.name = Some(value.to_string());
        }
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        match field.name() {
            "dropped_span_count" => self.dropped_span_count = Some(value),
            "dropped_logs_count" => self.dropped_logs_count = Some(value),
            _ => {}
        }
    }

    fn record_debug(&mut self, _field: &tracing::field::Field, _value: &dyn Debug) {}
}

impl<S> Layer<S> for DropEvents
where
    S: tracing::Subscriber,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let name = visitor.name.clone().unwrap_or_else(|| event.metadata().name().to_string());
        if name.contains("Dropped") {
            self.events.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(DropEvent {
                name,
                dropped_span_count: visitor.dropped_span_count,
                dropped_logs_count: visitor.dropped_logs_count,
            });
        }
    }
}

/// Accept connections forever, handing each to a thread that answers
/// 500 for traces and 200 for everything else, after a long delay so
/// the batch workers fall behind the floods. Every completed request
/// bumps `requests`, so the test can observe when the workers go quiet.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, requests: Arc<AtomicUsize>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let requests = Arc::clone(&requests);
                thread::spawn(move || handle(stream, &requests));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request, then answer it: 500 for traces (so the trace
/// export fails), 200 for logs and metrics.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, requests: &AtomicUsize) {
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
    // Slow export: a batch takes 500 ms, so the workers fall far
    // behind the big flood below and the queues stay full.
    thread::sleep(Duration::from_millis(500));
    let status = if request_line.contains("/v1/traces") {
        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n"
    } else {
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
    };
    let _ = reader.get_mut().write_all(status.as_bytes());
    let _ = reader.get_mut().flush();
    requests.fetch_add(1, Ordering::SeqCst);
}

/// Wait until no collector request has completed for a full second
/// — longer than one 500 ms export, so no export is in flight — or
/// `limit` elapses. Returns whether quiescence was observed.
fn wait_for_quiescence(requests: &AtomicUsize, limit: Duration) -> bool {
    let start = Instant::now();
    let mut last_count = requests.load(Ordering::SeqCst);
    let mut quiet_since = Instant::now();
    while start.elapsed() < limit {
        thread::sleep(Duration::from_millis(250));
        let count = requests.load(Ordering::SeqCst);
        if count == last_count {
            if quiet_since.elapsed() >= Duration::from_secs(1) {
                return true;
            }
        } else {
            last_count = count;
            quiet_since = Instant::now();
        }
    }
    false
}

/// Emit `count` spans and log events. Spans are entered so they
/// definitely flow to the batch processor on close.
fn flood(count: usize) {
    for _ in 0..count {
        tracing::info_span!("flood").in_scope(|| {
            tracing::info!("flood log");
        });
    }
}

#[test]
fn shutdown_reports_first_error_is_idempotent_and_emits_drop_events() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let requests = Arc::new(AtomicUsize::new(0));
    thread::spawn({
        let requests = Arc::clone(&requests);
        move || serve(listener, requests)
    });

    let mut guard = Config::builder()
        .service_name("shutdown-test")
        .exporter(
            Exporter::builder()
                .endpoint(format!("http://127.0.0.1:{port}"))
                .timeout(Duration::from_secs(2))
                .build(),
        )
        .tracing(TracingConfig::builder().batch_schedule_delay(Duration::from_secs(60)).build())
        .logs(LogsConfig::builder().batch_schedule_delay(Duration::from_secs(60)).build())
        .metrics(MetricsConfig::builder().export_interval(Duration::from_secs(60)).build())
        .init()
        .expect("init with endpoint succeeds");

    // Phase A: a small flood stays queued (40 spans is far below the
    // 512 batch size, and the 60 s schedule never fires), so the flush
    // observes the failing trace export and reports the first error.
    flood(40);
    let err = guard.flush().expect_err("flush must report the failing trace export");
    assert!(err.to_string().contains("trace flush"), "first error is the trace flush: {err}");

    // Phase B: a flood far larger than the 2048-deep queues, against
    // the 500 ms collector, so spans and logs drop. The flood's own
    // spans do NOT pin the shutdown error: the batch-size trigger makes
    // the workers export aggressively, and an export that starts while
    // spans are still arriving sweeps up the tail — in four runs with
    // three flood sizes the shutdown's flush always found empty queues
    // and returned Ok. The error is pinned instead by one probe span
    // and log, emitted after the workers go quiet (see
    // `wait_for_quiescence`: no export in flight to sweep the probe up)
    // and immediately shut down:
    // the probe is guaranteed queued, and the shutdown's flush exports
    // it into the 500.
    if let Some(metrics) = guard.metrics() {
        metrics.counter("shutdown_test_total").add(1, &[]);
    }
    flood(5_000);
    assert!(
        wait_for_quiescence(&requests, Duration::from_secs(15)),
        "workers did not go quiet after the flood; the probe would be swept up"
    );
    tracing::info_span!("shutdown_probe").in_scope(|| {
        tracing::info!("shutdown probe log");
    });

    // Shutdown under the capturing subscriber: the SDK emits the drop
    // events on the calling thread, so `with_default` sees them. The
    // shutdown must stay bounded by the configured 2 s exporter
    // timeout per provider.
    let drops = DropEvents::default();
    let seen = Arc::clone(&drops.events);
    let subscriber = Registry::default().with(drops);
    let started = Instant::now();
    let err = tracing::subscriber::with_default(subscriber, || {
        guard.shutdown().expect_err("shutdown must report the failing trace export")
    });
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "shutdown took {:?}; it must be bounded by the configured timeout",
        started.elapsed()
    );
    assert!(
        err.to_string().contains("trace flush"),
        "shutdown reports the first export error (via its flush-first step): {err}"
    );

    // A second shutdown is a no-op that returns `Ok(())`, and dropping
    // the guard afterwards never panics.
    guard.shutdown().expect("second shutdown is a no-op");

    // Clone the events out so the lock is not held across the asserts.
    let events = seen.lock().expect("DropEvents lock is never poisoned").clone();
    let Some(spans) = events.iter().find(|event| event.name == "BatchSpanProcessor.SpansDropped")
    else {
        panic!("SpansDropped event fires on shutdown after drops: {events:?}");
    };
    assert!(spans.dropped_span_count.unwrap_or(0) >= 1, "at least one span dropped: {spans:?}");
    let Some(logs) = events.iter().find(|event| event.name == "BatchLogProcessor.LogsDropped")
    else {
        panic!("LogsDropped event fires on shutdown after drops: {events:?}");
    };
    assert!(logs.dropped_logs_count.unwrap_or(0) >= 1, "at least one log dropped: {logs:?}");
}

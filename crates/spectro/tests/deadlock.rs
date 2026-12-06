//! Deadlock regression: the PR #3356 tokio deadlock pattern does not
//! reproduce in spectro.
//!
//! Upstream (opentelemetry-rust issue #2802 / PR #3356, closed
//! unmerged): the experimental async-runtime processors spawned work
//! on the user's tokio runtime and then blocked the only worker thread
//! waiting for the reply, deadlocking single-threaded runtimes; and
//! the thread-based processors drive tonic exports on the SDK batch
//! worker thread with no tokio context entered. spectro uses only the
//! thread-based processors, never an async-runtime one, and its only
//! async shutdown path is [`Guard::shutdown_async`] over
//! `spawn_blocking`.
//!
//! One `init()` per file (the global subscriber can only be installed
//! once per process). The guard here uses the gRPC transport against a
//! listener that accepts TCP and never answers, so the export is the
//! interesting case: if the tonic export hung or panicked on the batch
//! worker thread, shutdown would stall until the configured timeout
//! instead of returning promptly. The second test builds a gRPC
//! exporter directly against a dead port (connection refused) and
//! exports through the SDK provider, to pin the fast-failure path
//! without spectro init.
//!
//! Note the pattern that is deliberately NOT tested here: calling the
//! sync `flush()`/`shutdown()` from inside the current-thread runtime
//! itself (even via a scoped thread) blocks the runtime's only thread,
//! so a tonic export that needs that runtime can never complete —
//! that is the documented reason to use `shutdown_async` instead, not
//! a deadlock in spectro.

#![cfg(all(feature = "traces", feature = "tokio", feature = "otlp-grpc"))]

use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use spectro::{Config, Exporter, Protocol};

/// The PR #3356 pattern, end to end: a current-thread runtime, a guard
/// whose exports must run on the SDK batch worker thread, and a
/// shutdown that must come back.
///
/// The fake endpoint accepts TCP and never answers, so the gRPC export
/// must fail on the configured 1 s exporter timeout — not hang, and
/// not panic the worker thread (either would surface as a much later
/// SDK timeout instead of the ~1 s export failure).
#[tokio::test(flavor = "current_thread")]
async fn current_thread_shutdown_async_with_grpc_export_completes() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind holding listener");
    let port = listener.local_addr().expect("local addr").port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    // Hold the connection open without answering.
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(30));
                        drop(stream);
                    });
                }
                Err(_) => return,
            }
        }
    });

    #[allow(unused_mut)]
    let mut config = Config::builder().service_name("deadlock-test").exporter(
        Exporter::builder()
            .endpoint(format!("http://127.0.0.1:{port}"))
            .protocol(Protocol::Grpc)
            .timeout(Duration::from_secs(1))
            .build(),
    );
    #[cfg(not(feature = "logs"))]
    let config = config.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let config = config.disable_metrics();
    let mut guard = config.init().expect("init with gRPC endpoint succeeds");

    for _ in 0..5 {
        tracing::info_span!("work").in_scope(|| {});
    }

    // The regression: shutdown from inside the single-threaded runtime
    // must return. `shutdown_async` moves the blocking shutdown onto
    // `spawn_blocking`, so the runtime thread stays free to drive the
    // tonic connection while the worker thread exports.
    let started = Instant::now();
    let outcome = tokio::time::timeout(Duration::from_secs(15), guard.shutdown_async()).await;
    let elapsed = started.elapsed();
    let result = outcome.expect("shutdown_async returns before the 15 s guard");
    eprintln!("shutdown_async with holding gRPC endpoint: {result:?} (elapsed {elapsed:?})");
    assert!(
        elapsed < Duration::from_secs(15),
        "shutdown_async took {elapsed:?}; the PR #3356 deadlock pattern reproduced"
    );

    // Idempotent: the second shutdown is a no-op returning `Ok(())`.
    guard.shutdown_async().await.expect("second shutdown_async is a no-op");
}

/// gRPC export on the SDK batch worker thread against a dead endpoint:
/// the export hangs, and the SDK's timeouts — not the exporter's — bound it.
///
/// Observed 2026-12-06 (opentelemetry-otlp 0.33.1, tonic): against a
/// port that refuses the connection, the export never completes — the
/// worker thread is still stuck in it after the 1 s exporter timeout.
/// The worker does NOT panic (no panic message from any thread),
/// and the process does NOT deadlock: `force_flush` fails at the
/// SDK's 5 s bound and `shutdown_with_timeout` fails at its own
/// bound, so both calls return. Contrast the holding-listener test
/// above, where the TCP connect succeeds and the same 1 s timeout
/// fails the export cleanly.
///
/// Mechanism (read from the 0.33.1 source, not assumed): the export
/// retries `Unavailable` (connection refused) with backoff, bounded by
/// the 1 s exporter deadline — so the retry loop itself would end at
/// 1 s. The hang is in the first export attempt: tonic's channel
/// needs a live tokio runtime to drive its connect task, and this
/// test's sync `force_flush` blocks the current-thread runtime that
/// created the channel, so the connect never progresses. That is the
/// same starvation the PR #3356 pattern warns about, here caused by
/// the test calling a sync flush from inside the runtime it starves —
/// the async-path test below (dead endpoint, `shutdown_async`, runtime
/// alive) shows the other side. This is upstream behaviour (tonic /
/// OTLP exporter), not something spectro controls: spectro never puts an
/// async runtime on the worker thread, and its shutdown stays bounded
/// because the SDK timeouts fire. The consequence to know about: a
/// dead gRPC endpoint makes a sync shutdown slow (~5 s flush timeout
/// + the shutdown timeout) and the final spans are lost.
///
/// The SDK's `force_flush` returns the export result, so it reports
/// the failure (here as the 5 s timeout); `shutdown_with_timeout`
/// maps the worker's reply to `Ok(())` only when the worker replies —
/// here the worker is stuck, so it returns the timeout error instead.
/// That is why spectro's `Guard::shutdown` flushes first (see `guard.rs`):
/// the flush is the reporting path, and it still reports an error here.
#[tokio::test(flavor = "current_thread")]
async fn grpc_export_on_worker_thread_dead_endpoint() {
    use opentelemetry::trace::{Span, Tracer, TracerProvider as _};
    use opentelemetry_otlp::WithExportConfig;
    use opentelemetry_sdk::trace::SdkTracerProvider;

    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_tonic()
        .with_endpoint("http://127.0.0.1:9")
        .with_timeout(Duration::from_secs(1))
        .build()
        .expect("gRPC exporter builds");
    let provider = SdkTracerProvider::builder().with_batch_exporter(exporter).build();
    let tracer = provider.tracer("deadlock-probe");
    let mut span = tracer.start("probe");
    span.end();

    let started = Instant::now();
    let flush = provider.force_flush();
    let flush_elapsed = started.elapsed();
    eprintln!("dead-endpoint force_flush: {flush:?} (elapsed {flush_elapsed:?})");
    assert!(
        flush_elapsed < Duration::from_secs(10),
        "force_flush took {flush_elapsed:?}; the worker-thread export hung"
    );
    assert!(flush.is_err(), "export to a dead endpoint must fail: {flush:?}");

    let started = Instant::now();
    let shutdown = provider.shutdown_with_timeout(Duration::from_secs(3));
    let shutdown_elapsed = started.elapsed();
    eprintln!("dead-endpoint shutdown: {shutdown:?} (elapsed {shutdown_elapsed:?})");
    assert!(
        shutdown_elapsed < Duration::from_secs(10),
        "shutdown took {shutdown_elapsed:?}; the worker-thread export hung"
    );
    // The worker is stuck in the hung export, so the SDK's shutdown
    // timeout fires and shutdown reports it — it does NOT swallow the
    // failure here, because swallowing only happens when the worker
    // replies. Bounded and reported, not a deadlock.
    assert!(
        shutdown.is_err(),
        "shutdown reports the timeout (worker stuck in the hung export): {shutdown:?}"
    );
}

/// gRPC export on the SDK batch worker thread against a dead endpoint,
/// from a blocking thread while the runtime stays alive.
///
/// Same dead endpoint as the test above, but the sync flush and
/// shutdown run on `spawn_blocking` while this test awaits — the
/// current-thread runtime keeps polling, so tonic's channel connect
/// task can run. If the flush fails promptly here (~1 s exporter
/// deadline) while the direct sync call above hangs to the 5 s SDK
/// bound, the hang is the runtime starvation, not the endpoint: the
/// channel needs a live runtime to drive its connect, and a sync
/// flush from inside the runtime it starves blocks exactly that.
/// (This is also why spectro's `shutdown_async` exists and why the
/// holding-listener test above uses it.)
#[tokio::test(flavor = "current_thread")]
async fn grpc_export_on_worker_thread_dead_endpoint_async_path() {
    use opentelemetry::trace::{Span, Tracer, TracerProvider as _};
    use opentelemetry_otlp::WithExportConfig;
    use opentelemetry_sdk::trace::SdkTracerProvider;

    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_tonic()
        .with_endpoint("http://127.0.0.1:9")
        .with_timeout(Duration::from_secs(1))
        .build()
        .expect("gRPC exporter builds");
    let provider = SdkTracerProvider::builder().with_batch_exporter(exporter).build();
    let tracer = provider.tracer("deadlock-probe");
    let mut span = tracer.start("probe");
    span.end();

    let started = Instant::now();
    let (flush, shutdown) = tokio::task::spawn_blocking(move || {
        let flush = provider.force_flush();
        let shutdown = provider.shutdown_with_timeout(Duration::from_secs(3));
        (flush, shutdown)
    })
    .await
    .expect("spawn_blocking runs");
    let elapsed = started.elapsed();
    eprintln!(
        "dead-endpoint async-path force_flush: {flush:?}, shutdown: {shutdown:?} (elapsed {elapsed:?})"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "async-path flush+shutdown took {elapsed:?}; the worker-thread export hung"
    );
    assert!(flush.is_err(), "export to a dead endpoint must fail: {flush:?}");
}

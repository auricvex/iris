//! Integration tests for the `TestTelemetry` harness (M16).
//!
//! The whole file needs the `test` feature: without it there is no
//! harness to exercise. Each test is additionally gated on the signal
//! feature it captures, so the file also compiles when only some
//! signals are enabled.

#![cfg(feature = "test")]

#[cfg(feature = "logs")]
use opentelemetry::Key;
#[cfg(any(feature = "traces", feature = "logs"))]
use opentelemetry::Value;
#[cfg(feature = "logs")]
use opentelemetry::logs::Severity;
#[cfg(feature = "metrics")]
use opentelemetry_sdk::metrics::data::{
    AggregatedMetrics, Metric, MetricData, ResourceMetrics, ScopeMetrics, SumDataPoint,
};
use spectro::TestTelemetry;

/// Find one exported metric by name.
#[cfg(feature = "metrics")]
fn find_metric<'a>(collected: &'a [ResourceMetrics], name: &str) -> Option<&'a Metric> {
    collected
        .iter()
        .flat_map(ResourceMetrics::scope_metrics)
        .flat_map(ScopeMetrics::metrics)
        .find(|metric| metric.name() == name)
}

/// The `u64` sum data points of a metric, as values in export order.
#[cfg(feature = "metrics")]
fn u64_sum_points(metric: &Metric) -> Result<Vec<u64>, String> {
    let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() else {
        return Err(format!("expected u64 sum data for {}", metric.name()));
    };
    Ok(sum.data_points().map(SumDataPoint::value).collect())
}

#[test]
#[cfg(feature = "traces")]
fn spans_are_captured_and_assertable() {
    let telemetry = TestTelemetry::new().expect("harness builds");
    tracing::subscriber::with_default(telemetry.subscriber(), || {
        let span = tracing::info_span!("work", job = "test");
        span.in_scope(|| {
            tracing::info!("inside");
        });
    });
    let spans = telemetry.spans().expect("spans read");
    assert_eq!(spans.len(), 1);
    let span = telemetry.span_named("work").expect("spans read").expect("span named work");
    assert_eq!(
        span.attributes.iter().find(|kv| kv.key.as_str() == "job").map(|kv| &kv.value),
        Some(&Value::from("test"))
    );
    assert!(telemetry.span_named("missing").expect("spans read").is_none());
}

#[test]
#[cfg(feature = "logs")]
fn logs_are_captured_and_assertable() {
    let telemetry =
        TestTelemetry::builder().service_name("log-svc").build().expect("harness builds");
    assert_eq!(telemetry.service_name(), "log-svc");
    tracing::subscriber::with_default(telemetry.subscriber(), || {
        tracing::info_span!("work").in_scope(|| {
            tracing::info!("hello from span");
        });
        tracing::info!("hello outside");
    });
    let logs = telemetry.logs().expect("logs read");
    assert_eq!(logs.len(), 2);
    let inside = telemetry
        .log_with_message("hello from span")
        .expect("logs read")
        .expect("log from inside the span");
    assert_eq!(inside.record.severity_number(), Some(Severity::Info));
    assert_eq!(
        inside.resource.get(&Key::new("service.name")),
        Some(Value::from("log-svc")),
        "the harness resource carries the configured service name"
    );
    assert!(telemetry.log_with_message("missing").expect("logs read").is_none());
    // A log emitted inside a span carries that span's trace id.
    #[cfg(feature = "traces")]
    {
        let span = telemetry.span_named("work").expect("spans read").expect("span named work");
        assert_eq!(
            inside.record.trace_context().map(|context| context.trace_id),
            Some(span.span_context.trace_id())
        );
    }
}

#[test]
#[cfg(feature = "metrics")]
fn metrics_are_captured_and_assertable() {
    let telemetry = TestTelemetry::new().expect("harness builds");
    telemetry.metrics_handle().expect("metrics handle").counter("requests_total").add(3, &[]);
    assert!(telemetry.has_metric_named("requests_total").expect("metrics read"));
    assert!(!telemetry.has_metric_named("missing_metric").expect("metrics read"));
    let collected = telemetry.metrics().expect("metrics read");
    let metric = find_metric(&collected, "requests_total").expect("metric exported");
    assert_eq!(u64_sum_points(metric).expect("u64 sum points"), vec![3]);
}

#[test]
#[cfg(feature = "traces")]
fn reset_clears_captured_data() {
    let telemetry = TestTelemetry::new().expect("harness builds");
    tracing::subscriber::with_default(telemetry.subscriber(), || {
        tracing::info_span!("work").in_scope(|| {});
    });
    assert_eq!(telemetry.spans().expect("spans read").len(), 1);
    telemetry.reset();
    assert_eq!(telemetry.spans().expect("spans read").len(), 0);
}

#[test]
#[cfg(all(feature = "traces", feature = "logs", feature = "metrics"))]
fn assert_before_shutdown_because_shutdown_wipes_spans_and_logs() {
    let mut telemetry = TestTelemetry::new().expect("harness builds");
    tracing::subscriber::with_default(telemetry.subscriber(), || {
        tracing::info_span!("work").in_scope(|| {
            tracing::info!("hello");
        });
    });
    telemetry.metrics_handle().expect("metrics handle").counter("requests_total").add(1, &[]);
    // Assert BEFORE shutdown: everything is present.
    assert_eq!(telemetry.spans().expect("spans read").len(), 1);
    assert_eq!(telemetry.logs().expect("logs read").len(), 1);
    assert!(telemetry.has_metric_named("requests_total").expect("metrics read"));
    telemetry.shutdown().expect("shutdown succeeds");
    // After shutdown the span and log capture is wiped (the SDK
    // in-memory exporters reset on shutdown); metrics survive.
    assert_eq!(telemetry.spans().expect("spans read").len(), 0);
    assert_eq!(telemetry.logs().expect("logs read").len(), 0);
    assert!(telemetry.has_metric_named("requests_total").expect("metrics read"));
}

#[test]
#[cfg(feature = "traces")]
fn deterministic_ids_are_sequential() {
    use opentelemetry::trace::{SpanId, TraceId};

    let telemetry =
        TestTelemetry::builder().deterministic_ids(true).build().expect("harness builds");
    tracing::subscriber::with_default(telemetry.subscriber(), || {
        tracing::info_span!("first").in_scope(|| {});
        tracing::info_span!("second").in_scope(|| {});
    });
    let first = telemetry.span_named("first").expect("spans read").expect("first span");
    let second = telemetry.span_named("second").expect("spans read").expect("second span");
    assert_eq!(first.span_context.trace_id(), TraceId::from(1_u128));
    assert_eq!(first.span_context.span_id(), SpanId::from(1_u64));
    assert_eq!(second.span_context.trace_id(), TraceId::from(2_u128));
    assert_eq!(second.span_context.span_id(), SpanId::from(2_u64));
}

/// Only one test in this binary installs the global subscriber: a
/// second install fails, and the install also wires the `log` bridge.
#[test]
#[cfg(not(feature = "tokio"))]
fn second_init_test_fails() {
    let _telemetry = TestTelemetry::init_test().expect("first global install succeeds");
    assert!(matches!(TestTelemetry::init_test(), Err(spectro::Error::SubscriberAlreadySet)));
}

#[tokio::test]
#[cfg(all(feature = "tokio", feature = "traces", feature = "logs"))]
async fn init_test_installs_global_subscriber_once_and_shutdown_async_works() {
    let mut telemetry = TestTelemetry::init_test().expect("first global install succeeds");
    assert!(matches!(TestTelemetry::init_test(), Err(spectro::Error::SubscriberAlreadySet)));
    tracing::info_span!("work").in_scope(|| {
        tracing::info!("hello");
    });
    log::info!("via the log crate");
    assert_eq!(telemetry.spans().expect("spans read").len(), 1);
    assert!(telemetry.log_with_message("hello").expect("logs read").is_some());
    assert!(telemetry.log_with_message("via the log crate").expect("logs read").is_some());
    telemetry.shutdown_async().await.expect("async shutdown succeeds");
    assert_eq!(telemetry.spans().expect("spans read").len(), 0);
}

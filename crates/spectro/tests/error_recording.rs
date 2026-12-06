//! Error recording produces a real `exception` span event in exported data.
//!
//! The whole file needs the `traces` feature: without it there is no span
//! module, no `OTel` layer, and no SDK tracer provider to export through.

#![cfg(feature = "traces")]

use opentelemetry_sdk::error::OTelSdkError;
use opentelemetry_sdk::trace::{
    InMemorySpanExporter, SdkTracerProvider, SimpleSpanProcessor, SpanData, SpanLimits,
};
use spectro::opentelemetry::trace::{Status, TracerProvider as _};
use spectro::opentelemetry::{KeyValue, Value};
use spectro::span::record_error;
use spectro::{InstrumentedResult, SpanExt, try_record, try_record_return};
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt;

/// Runs `run` inside spans backed by a provider that exports to the
/// SDK's in-memory exporter, and returns the exported spans.
///
/// The SDK `testing` feature is enabled in spectro's dev-dependencies,
/// so `InMemorySpanExporter` is available to integration tests; there
/// is no need for a hand-rolled collecting exporter here. The exporter
/// read is fallible (its lock can be poisoned), so the error is
/// returned for the calling test to assert on.
fn exported_spans<F: FnOnce()>(limits: SpanLimits, run: F) -> Result<Vec<SpanData>, OTelSdkError> {
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_span_processor(SimpleSpanProcessor::new(exporter.clone()))
        .with_span_limits(limits)
        .build();
    let tracer = provider.tracer("spectro-error-recording-test");
    let subscriber = Registry::default().with(tracing_opentelemetry::layer().with_tracer(tracer));
    tracing::subscriber::with_default(subscriber, run);
    // The simple processor exports synchronously on span end, so every
    // span is already collected. Read the capture BEFORE shutting down:
    // the in-memory exporter wipes it on provider shutdown.
    let spans = exporter.get_finished_spans()?;
    let _ = provider.shutdown();
    Ok(spans)
}

/// Finds the value of an attribute by key.
fn attribute<'a>(attributes: &'a [KeyValue], key: &str) -> Option<&'a Value> {
    attributes.iter().find(|kv| kv.key.as_str() == key).map(|kv| &kv.value)
}

/// Returns the `exception` events on a span.
fn exception_events(span: &SpanData) -> Vec<&opentelemetry::trace::Event> {
    span.events.iter().filter(|event| event.name.as_ref() == "exception").collect()
}

/// Returns the single `exception` event on a span, or `None` when the
/// span does not carry exactly one event in total and exactly one
/// `exception` event — so a duplicate recording path fails the caller's
/// assertion instead of just adding noise.
fn single_exception_event(span: &SpanData) -> Option<&opentelemetry::trace::Event> {
    if span.events.len() != 1 {
        return None;
    }
    let events = exception_events(span);
    if events.len() != 1 {
        return None;
    }
    events.into_iter().next()
}

#[test]
fn record_error_sets_status_event_and_error_type() {
    // `type_name` is toolchain-defined (`core::io::error::Error` on this
    // toolchain, where `std::io::Error` is a re-export of core), so the
    // test computes the expected name the same way the library does
    // instead of hardcoding one spelling.
    let expected_type = std::any::type_name::<std::io::Error>();
    let spans = exported_spans(SpanLimits::default(), || {
        let span = tracing::info_span!("work");
        span.in_scope(|| {
            let error = std::io::Error::new(std::io::ErrorKind::NotFound, "boom");
            span.record_error(&error);
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 1);
    let span = spans.first().expect("one exported span");
    assert_eq!(span.status, Status::error("boom"));
    let event = single_exception_event(span).expect("one exception event");
    assert_eq!(attribute(&event.attributes, "exception.message"), Some(&Value::from("boom")));
    assert_eq!(attribute(&event.attributes, "exception.type"), Some(&Value::from(expected_type)));
    assert!(
        attribute(&event.attributes, "exception.stacktrace").is_none(),
        "a Display-only error carries no stacktrace"
    );
    assert_eq!(attribute(&span.attributes, "error.type"), Some(&Value::from(expected_type)));
}

#[test]
fn free_record_error_records_to_current_span() {
    let spans = exported_spans(SpanLimits::default(), || {
        let span = tracing::info_span!("work");
        span.in_scope(|| {
            record_error(&std::io::Error::other("free"));
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 1);
    let event = single_exception_event(spans.first().expect("one exported span"))
        .expect("one exception event");
    assert_eq!(attribute(&event.attributes, "exception.message"), Some(&Value::from("free")));
    assert_eq!(spans.first().expect("one exported span").status, Status::error("free"));
}

#[test]
fn record_exception_includes_stacktrace_when_supplied() {
    let spans = exported_spans(SpanLimits::default(), || {
        let with = tracing::info_span!("with-stacktrace");
        with.in_scope(|| {
            with.record_exception("MyError", "bad thing", Some("frame 0\nframe 1"));
        });
        let without = tracing::info_span!("without-stacktrace");
        without.in_scope(|| {
            without.record_exception("MyError", "bad thing", None);
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 2);
    let with = spans
        .iter()
        .find(|span| span.name.as_ref() == "with-stacktrace")
        .expect("span with-stacktrace");
    let event = single_exception_event(with).expect("one exception event");
    assert_eq!(
        attribute(&event.attributes, "exception.stacktrace"),
        Some(&Value::from("frame 0\nframe 1"))
    );
    assert_eq!(attribute(&event.attributes, "exception.type"), Some(&Value::from("MyError")));
    assert_eq!(with.status, Status::error("bad thing"));
    let without = spans
        .iter()
        .find(|span| span.name.as_ref() == "without-stacktrace")
        .expect("span without-stacktrace");
    let event = single_exception_event(without).expect("one exception event");
    assert!(attribute(&event.attributes, "exception.stacktrace").is_none());
}

#[test]
fn instrumented_result_and_macros_delegate_to_record_error() {
    fn fallible_with_early_return() -> Result<(), std::io::Error> {
        let failed: Result<(), std::io::Error> = Err(std::io::Error::other("via early return"));
        try_record_return!(failed);
        Ok(())
    }

    let spans = exported_spans(SpanLimits::default(), || {
        let span = tracing::info_span!("work");
        span.in_scope(|| {
            let failed: Result<(), std::io::Error> = Err(std::io::Error::other("via result"));
            assert!(failed.record_to_span().is_err());

            let failed_again: Result<(), std::io::Error> = Err(std::io::Error::other("via macro"));
            assert!(try_record!(failed_again).is_err());

            assert!(fallible_with_early_return().is_err());
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 1);
    let span = spans.first().expect("one exported span");
    assert_eq!(span.events.len(), 3, "one exception event per recorded error");
    let messages: Vec<Option<&Value>> = exception_events(span)
        .iter()
        .map(|event| attribute(&event.attributes, "exception.message"))
        .collect();
    assert!(messages.contains(&Some(&Value::from("via result"))));
    assert!(messages.contains(&Some(&Value::from("via macro"))));
    assert!(messages.contains(&Some(&Value::from("via early return"))));
}

#[test]
fn span_event_limit_defaults_to_128() {
    // SDK 0.33 enforces `SpanLimits::default().max_events_per_span`
    // (128) inside `Span::add_event_with_timestamp`: events past the
    // limit are dropped and counted, never stored.
    let spans = exported_spans(SpanLimits::default(), || {
        let span = tracing::info_span!("work");
        span.in_scope(|| {
            for _ in 0..150 {
                record_error(&std::io::Error::other("boom"));
            }
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 1);
    let span = spans.first().expect("one exported span");
    assert_eq!(span.events.len(), 128);
    assert_eq!(span.events.dropped_count, 22);
    assert_eq!(exception_events(span).len(), 128);
}

#[test]
fn configured_span_event_limit_is_enforced() {
    let limits = SpanLimits { max_events_per_span: 3, ..SpanLimits::default() };
    let spans = exported_spans(limits, || {
        let span = tracing::info_span!("work");
        span.in_scope(|| {
            for _ in 0..10 {
                record_error(&std::io::Error::other("boom"));
            }
        });
    })
    .expect("exporter reads spans");
    assert_eq!(spans.len(), 1);
    let span = spans.first().expect("one exported span");
    assert_eq!(span.events.len(), 3);
    assert_eq!(span.events.dropped_count, 7);
}

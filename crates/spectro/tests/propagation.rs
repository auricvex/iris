//! Propagation tests through the public API: builder propagators and the
//! global propagator installed by init.
//!
//! `OTEL_PROPAGATORS` parsing is covered by unit tests through the
//! deterministic `read_env_from` parser (see `src/env/`): this crate
//! forbids `unsafe` code and edition 2024 makes `std::env::set_var`
//! unsafe, so integration tests cannot mutate the process environment.

#![cfg(feature = "traces")]

use std::collections::HashMap;

use spectro::opentelemetry::trace::{
    SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState,
};
use spectro::opentelemetry::{Context, global};
use spectro::{Config, Propagator};

#[test]
fn propagator_values_build() {
    for propagators in [
        vec![Propagator::TraceContext],
        vec![Propagator::Baggage],
        vec![Propagator::B3],
        vec![Propagator::B3Multi],
        vec![Propagator::Jaeger],
        vec![Propagator::XRay],
        vec![],
        vec![
            Propagator::TraceContext,
            Propagator::Baggage,
            Propagator::B3Multi,
            Propagator::Jaeger,
            Propagator::XRay,
        ],
    ] {
        Config::builder().propagators(propagators).build().expect("propagator sets build");
    }
}

/// The one init test in this file: the global subscriber can only be set
/// once per process. After init, the global propagator must inject a
/// `traceparent` header for a sampled context.
#[test]
fn init_installs_the_configured_propagators() {
    let builder = Config::builder()
        .service_name("propagation-init-test")
        .propagators([Propagator::TraceContext, Propagator::Baggage]);
    #[cfg(not(feature = "logs"))]
    let builder = builder.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let builder = builder.disable_metrics();
    let mut guard = builder.init().expect("init succeeds");
    let span_context = SpanContext::new(
        TraceId::from(0x0000_0000_0000_004d_0000_0000_0000_0016_u128),
        SpanId::from(0x0000_0000_0001_7c29_u64),
        TraceFlags::SAMPLED,
        true,
        TraceState::default(),
    );
    let cx = Context::default().with_remote_span_context(span_context);
    let mut headers = HashMap::new();
    global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&cx, &mut headers);
    });
    assert_eq!(
        headers.get("traceparent").map(String::as_str),
        Some("00-000000000000004d0000000000000016-0000000000017c29-01"),
        "the global propagator must inject traceparent: {headers:?}"
    );
    guard.shutdown().expect("shutdown succeeds");
}

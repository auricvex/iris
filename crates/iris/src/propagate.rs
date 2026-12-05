//! Global context propagation setup.
//!
//! Builds the composite propagator from [`Config::propagators`](crate::config::Config)
//! and installs it as the process-global propagator at init. The default
//! is W3C `TraceContext` plus `Baggage`; Jaeger, B3, and X-Ray are opt-in
//! legacy formats for interop with older systems.
//!
//! Baggage limits (8192 bytes total, 64 entries) are enforced by the
//! SDK's [`Baggage`] type on insertion, so the baggage propagator drops
//! entries past the limits instead of propagating unbounded headers.
//! Never put secrets or PII in baggage: it travels in headers, any hop
//! can read it, and it is not encrypted.
//!
//! [`Baggage`]: opentelemetry::baggage::Baggage

use std::borrow::Cow;

use opentelemetry::Context;
use opentelemetry::propagation::text_map_propagator::FieldIter;
use opentelemetry::propagation::{
    Extractor, Injector, TextMapCompositePropagator, TextMapPropagator,
};
use opentelemetry::trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState};
use opentelemetry_sdk::propagation::{BaggagePropagator, TraceContextPropagator};

use crate::config::{Config, Propagator};

/// Box a concrete propagator as a trait object.
fn boxed(
    propagator: impl TextMapPropagator + Send + Sync + 'static,
) -> Box<dyn TextMapPropagator + Send + Sync> {
    Box::new(propagator)
}

/// Build the composite propagator for the configured formats, in order.
///
/// B3 is legacy: `opentelemetry-zipkin` is deprecated upstream (Zipkin
/// itself now speaks OTLP), but its propagator is still the only
/// maintained B3 implementation for SDK 0.33, so it is kept behind the
/// opt-in `b3`/`b3multi` values.
#[allow(deprecated)]
pub(crate) fn build_propagator(config: &Config) -> TextMapCompositePropagator {
    let propagators: Vec<Box<dyn TextMapPropagator + Send + Sync>> = config
        .propagators
        .iter()
        .map(|kind| match kind {
            Propagator::TraceContext => boxed(TraceContextPropagator::new()),
            Propagator::Baggage => boxed(BaggagePropagator::new()),
            Propagator::B3 => boxed(opentelemetry_zipkin::Propagator::with_encoding(
                opentelemetry_zipkin::B3Encoding::SingleHeader,
            )),
            Propagator::B3Multi => boxed(opentelemetry_zipkin::Propagator::with_encoding(
                opentelemetry_zipkin::B3Encoding::MultipleHeader,
            )),
            Propagator::Jaeger => boxed(JaegerPropagator::new()),
            Propagator::XRay => boxed(opentelemetry_aws::trace::XrayPropagator::new()),
        })
        .collect();
    TextMapCompositePropagator::new(propagators)
}

/// Install the configured propagators as the process-global propagator.
pub(crate) fn set_global_propagator(config: &Config) {
    opentelemetry::global::set_text_map_propagator(build_propagator(config));
}

/// Jaeger propagator (`uber-trace-id`).
///
/// Ported from the deprecated upstream `opentelemetry-jaeger-propagator`
/// 0.32 crate, which has no release compatible with SDK 0.33: the header
/// format is `{trace-id}:{span-id}:{parent-span-id}:{flags}`, with the
/// parent span id deprecated (always `0` on inject, ignored on
/// extract), `uberctx-` headers carried as trace state, and short trace
/// / span ids left-padded with zeros. The flags byte is parsed the way
/// upstream parses it (decimal, at most two digits); bit 0 means sampled,
/// bit 1 means debug (only when sampled).
#[derive(Debug, Clone)]
pub(crate) struct JaegerPropagator {
    header_name: &'static str,
    baggage_prefix: &'static str,
    fields: [String; 1],
}

impl Default for JaegerPropagator {
    fn default() -> Self {
        Self::new()
    }
}

impl JaegerPropagator {
    /// Create a Jaeger propagator for the standard header.
    pub(crate) fn new() -> Self {
        Self {
            header_name: "uber-trace-id",
            baggage_prefix: "uberctx-",
            fields: ["uber-trace-id".to_string()],
        }
    }

    /// Extract a span context from the `uber-trace-id` header, if valid.
    fn extract_span_context(&self, extractor: &dyn Extractor) -> Option<SpanContext> {
        let mut header_value = Cow::from(extractor.get(self.header_name).unwrap_or(""));
        // A header without ':' may be URL-encoded; try decoding it first.
        if !header_value.contains(':') {
            header_value = Cow::from(header_value.replace("%3A", ":"));
        }
        let parts = header_value.split_terminator(':').collect::<Vec<&str>>();
        let [trace_id, span_id, _parent_span_id, flags] = parts.as_slice() else {
            return None;
        };
        match (
            Self::extract_trace_id(trace_id),
            Self::extract_span_id(span_id),
            // The parent span id is deprecated; ignore it.
            Self::extract_trace_flags(flags),
            self.extract_trace_state(extractor),
        ) {
            (Ok(trace_id), Ok(span_id), Ok(flags), Ok(state)) => {
                Some(SpanContext::new(trace_id, span_id, flags, true, state))
            }
            _ => None,
        }
    }

    /// Extract a trace id (up to 32 hex digits; shorter ids are valid).
    fn extract_trace_id(trace_id: &str) -> Result<TraceId, ()> {
        if trace_id.len() > 32 {
            return Err(());
        }
        TraceId::from_hex(trace_id).map_err(|_| ())
    }

    /// Extract a span id (16 hex digits; shorter ids are left-padded).
    fn extract_span_id(span_id: &str) -> Result<SpanId, ()> {
        match span_id.len() {
            16 => SpanId::from_hex(span_id).map_err(|_| ()),
            17.. => Err(()),
            _ => {
                let padded = format!("{span_id:0>16}");
                SpanId::from_hex(&padded).map_err(|_| ())
            }
        }
    }

    /// Extract the flags byte: bit 0 sampled, bit 1 debug (only when sampled).
    fn extract_trace_flags(flag: &str) -> Result<TraceFlags, ()> {
        const DEBUG_FLAG: TraceFlags = TraceFlags::new(0x04);
        if flag.len() > 2 {
            return Err(());
        }
        let flag = flag.parse::<u8>().map_err(|_| ())?;
        if flag & 0x01 == 0x01 {
            if flag & 0x02 == 0x02 {
                Ok(TraceFlags::SAMPLED | DEBUG_FLAG)
            } else {
                Ok(TraceFlags::SAMPLED)
            }
        } else {
            // A debug flag without the sampled flag is just "not sampled".
            Ok(TraceFlags::default())
        }
    }

    /// Extract `uberctx-` headers as trace state.
    fn extract_trace_state(&self, extractor: &dyn Extractor) -> Result<TraceState, ()> {
        let baggage_keys = extractor
            .keys()
            .into_iter()
            .filter(|key| key.starts_with(self.baggage_prefix))
            .filter_map(|key| extractor.get(key).map(|value| (key.to_string(), value.to_string())));
        TraceState::from_key_value(baggage_keys).map_err(|_| ())
    }
}

impl TextMapPropagator for JaegerPropagator {
    fn inject_context(&self, cx: &Context, injector: &mut dyn Injector) {
        const DEBUG_FLAG: TraceFlags = TraceFlags::new(0x04);
        let span = cx.span();
        let span_context = span.span_context();
        if span_context.is_valid() {
            let flag: u8 = if span_context.is_sampled() {
                if span_context.trace_flags() & DEBUG_FLAG == DEBUG_FLAG { 0x03 } else { 0x01 }
            } else {
                0x00
            };
            let header_value = format!(
                "{}:{}:{:01}:{:01x}",
                span_context.trace_id(),
                span_context.span_id(),
                "0",
                flag,
            );
            injector.set(self.header_name, header_value);
        }
    }

    fn extract_with_context(&self, cx: &Context, extractor: &dyn Extractor) -> Context {
        self.extract_span_context(extractor)
            .map_or_else(|| cx.clone(), |span_context| cx.with_remote_span_context(span_context))
    }

    fn fields(&self) -> FieldIter<'_> {
        FieldIter::new(self.fields.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use opentelemetry::baggage::BaggageExt;

    use super::*;
    use crate::config::ConfigBuilder;

    /// A sampled test span context.
    fn test_span_context() -> SpanContext {
        SpanContext::new(
            TraceId::from(0x0000_0000_0000_004d_0000_0000_0000_0016_u128),
            SpanId::from(0x0000_0000_0001_7c29_u64),
            TraceFlags::SAMPLED,
            true,
            TraceState::default(),
        )
    }

    /// A context carrying the test span context.
    fn test_context() -> Context {
        Context::default().with_remote_span_context(test_span_context())
    }

    #[test]
    fn jaeger_round_trips() {
        let propagator = JaegerPropagator::new();
        let mut headers = HashMap::new();
        propagator.inject_context(&test_context(), &mut headers);
        assert_eq!(
            headers.get("uber-trace-id").map(String::as_str),
            Some("000000000000004d0000000000000016:0000000000017c29:0:1")
        );
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.span().span_context(), &test_span_context());
    }

    #[test]
    fn jaeger_extract_pads_short_ids() {
        let propagator = JaegerPropagator::new();
        let headers = HashMap::from([(
            "uber-trace-id".to_string(),
            "4d0000000000000016:17c29:0:1".to_string(),
        )]);
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.span().span_context(), &test_span_context());
    }

    #[test]
    fn jaeger_extract_rejects_invalid_headers() {
        let propagator = JaegerPropagator::new();
        for header in ["", "not-a-trace", "aa:bb:cc", "zz:0000000000017c29:0:1"] {
            let headers = HashMap::from([("uber-trace-id".to_string(), header.to_string())]);
            let extracted = propagator.extract_with_context(&Context::default(), &headers);
            assert!(
                !extracted.span().span_context().is_valid(),
                "{header} must not produce a span context"
            );
        }
    }

    #[test]
    #[allow(deprecated)]
    fn b3_single_and_multi_round_trip() {
        let single = opentelemetry_zipkin::Propagator::with_encoding(
            opentelemetry_zipkin::B3Encoding::SingleHeader,
        );
        let mut headers = HashMap::new();
        single.inject_context(&test_context(), &mut headers);
        assert!(headers.contains_key("b3"), "{headers:?}");
        let extracted = single.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.span().span_context(), &test_span_context());

        let multi = opentelemetry_zipkin::Propagator::with_encoding(
            opentelemetry_zipkin::B3Encoding::MultipleHeader,
        );
        let mut headers = HashMap::new();
        multi.inject_context(&test_context(), &mut headers);
        assert!(headers.contains_key("x-b3-traceid"), "{headers:?}");
        let extracted = multi.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.span().span_context(), &test_span_context());
    }

    #[test]
    fn xray_round_trips() {
        let propagator = opentelemetry_aws::trace::XrayPropagator::new();
        let mut headers = HashMap::new();
        propagator.inject_context(&test_context(), &mut headers);
        assert!(headers.contains_key("x-amzn-trace-id"), "{headers:?}");
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.span().span_context(), &test_span_context());
    }

    #[test]
    fn baggage_entry_limit_is_64() {
        let propagator = BaggagePropagator::new();
        let header = (0..65).map(|i| format!("k{i}=v{i}")).collect::<Vec<_>>().join(",");
        let headers = HashMap::from([("baggage".to_string(), header)]);
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.baggage().len(), 64);
    }

    #[test]
    fn baggage_header_over_8192_bytes_is_dropped() {
        let propagator = BaggagePropagator::new();
        // Two 5000-byte values total ~10006 bytes: the SDK enforces the
        // 8192-byte limit up-front on the whole header, so nothing survives.
        let big = "x".repeat(5000);
        let header = format!("k1={big},k2={big}");
        let headers = HashMap::from([("baggage".to_string(), header)]);
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.baggage().len(), 0);
    }

    #[test]
    fn baggage_header_under_8192_bytes_is_kept() {
        let propagator = BaggagePropagator::new();
        // Two 4000-byte values total ~8007 bytes: under the limit, kept.
        let big = "x".repeat(4000);
        let header = format!("k1={big},k2={big}");
        let headers = HashMap::from([("baggage".to_string(), header)]);
        let extracted = propagator.extract_with_context(&Context::default(), &headers);
        assert_eq!(extracted.baggage().len(), 2);
    }

    #[test]
    fn composite_propagator_covers_all_formats() {
        let env = crate::env::read_env_from(&HashMap::new()).unwrap();
        let config = ConfigBuilder::new()
            .propagators([
                Propagator::TraceContext,
                Propagator::Baggage,
                Propagator::B3,
                Propagator::B3Multi,
                Propagator::Jaeger,
                Propagator::XRay,
            ])
            .build_with_env(&env)
            .unwrap();
        let composite = build_propagator(&config);
        let fields: Vec<&str> = composite.fields().collect();
        for expected in
            ["traceparent", "baggage", "b3", "x-b3-traceid", "uber-trace-id", "x-amzn-trace-id"]
        {
            assert!(fields.contains(&expected), "{expected} missing from {fields:?}");
        }
    }
}

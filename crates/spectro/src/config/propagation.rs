//! Context propagation format selection.
//!
//! The default composite is W3C `TraceContext` plus `Baggage`, as the spec
//! requires. Jaeger, B3, and X-Ray are opt-in legacy formats: they exist
//! for interop with older systems, not for new deployments.
//!
//! Baggage travels in headers alongside trace context. Never put secrets,
//! passwords, tokens, or other PII in baggage: any hop can read it, and
//! it is not encrypted.

use std::str::FromStr;

/// A context propagation format.
///
/// Select with [`ConfigBuilder::propagators`](super::ConfigBuilder::propagators)
/// or the `OTEL_PROPAGATORS` environment variable (comma-separated).
/// Unknown values fail init with a typed error naming the variable.
///
/// Non-exhaustive: new propagation formats may be added in a minor
/// release, so match on it with a wildcard arm.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Propagator {
    /// W3C Trace Context (`traceparent` / `tracestate`). Default.
    #[default]
    TraceContext,
    /// W3C Baggage (`baggage`). Default, alongside [`Propagator::TraceContext`].
    Baggage,
    /// B3 single header (`b3`). Legacy; prefer `TraceContext`.
    B3,
    /// B3 multiple headers (`X-B3-*`). Legacy; prefer `TraceContext`.
    B3Multi,
    /// Jaeger (`uber-trace-id`). Legacy; prefer `TraceContext`.
    ///
    /// Implemented in spectro because the upstream propagator crate is
    /// deprecated and has no release compatible with SDK 0.33.
    Jaeger,
    /// AWS X-Ray (`X-Amzn-Trace-Id`). Legacy; prefer `TraceContext`.
    XRay,
}

impl Propagator {
    /// Returns the `OTEL_PROPAGATORS` name for this format.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TraceContext => "tracecontext",
            Self::Baggage => "baggage",
            Self::B3 => "b3",
            Self::B3Multi => "b3multi",
            Self::Jaeger => "jaeger",
            Self::XRay => "xray",
        }
    }
}

impl FromStr for Propagator {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "tracecontext" => Ok(Self::TraceContext),
            "baggage" => Ok(Self::Baggage),
            "b3" => Ok(Self::B3),
            "b3multi" => Ok(Self::B3Multi),
            "jaeger" => Ok(Self::Jaeger),
            "xray" => Ok(Self::XRay),
            other => Err(format!("unknown propagator: {other}")),
        }
    }
}

impl std::fmt::Display for Propagator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propagator_parsing() {
        assert_eq!("tracecontext".parse::<Propagator>().unwrap(), Propagator::TraceContext);
        assert_eq!("BAGGAGE".parse::<Propagator>().unwrap(), Propagator::Baggage);
        assert_eq!("b3".parse::<Propagator>().unwrap(), Propagator::B3);
        assert_eq!("b3multi".parse::<Propagator>().unwrap(), Propagator::B3Multi);
        assert_eq!("jaeger".parse::<Propagator>().unwrap(), Propagator::Jaeger);
        assert_eq!("xray".parse::<Propagator>().unwrap(), Propagator::XRay);
        assert!("datadog".parse::<Propagator>().is_err());
    }
}

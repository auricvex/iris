//! Trace provider construction.
//!
//! Turns the tracing section of [`Config`](crate::config::Config) into an
//! SDK tracer provider: the sampler from [`sampler_from`] plus the OTLP
//! span exporter built by the transport module. The
//! `tracing-opentelemetry` layer itself is wired up by the crate facade,
//! not here.

use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::{ParentBasedSampler, Sampler, SdkTracerProvider};

use crate::config::{Config, Sampling};
use crate::error::{Error, Result};

/// Translate iris sampling configuration into an SDK sampler.
///
/// The translation is recursive: a [`Sampling::ParentBased`] sampler nests
/// one child sampler per branch, each translated the same way.
pub(crate) fn sampler_from(sampling: &Sampling) -> Sampler {
    match sampling {
        Sampling::AlwaysOn => Sampler::AlwaysOn,
        Sampling::AlwaysOff => Sampler::AlwaysOff,
        Sampling::TraceIdRatio(ratio) => Sampler::TraceIdRatioBased(*ratio),
        Sampling::ParentBased(parent) => Sampler::ParentBased(Box::new(
            ParentBasedSampler::new(sampler_from(&parent.root))
                .with_remote_parent_sampled(sampler_from(&parent.remote_parent_sampled))
                .with_remote_parent_not_sampled(sampler_from(&parent.remote_parent_not_sampled))
                .with_local_parent_sampled(sampler_from(&parent.local_parent_sampled))
                .with_local_parent_not_sampled(sampler_from(&parent.local_parent_not_sampled)),
        )),
    }
}

/// Build the SDK tracer provider for the given configuration.
///
/// The provider uses the configured sampler and the OTLP span exporter for
/// the configured exporter. No span processor other than the SDK batch
/// processor is configured here, and the default (random) ID generator is
/// kept.
///
/// Fails with [`Error::InvalidConfig`] when tracing or the exporter is not
/// configured, or when no transport feature is enabled to export with. The
/// transport check is a backstop: the facade also fails fast in that
/// configuration, so direct callers of this function see the same error.
pub(crate) fn build_tracer_provider(
    config: &Config,
    resource: &Resource,
) -> Result<SdkTracerProvider> {
    let Some(tracing) = config.tracing.as_ref() else {
        return Err(Error::invalid_config("tracing", "tracing is not configured"));
    };
    let Some(exporter) = config.exporter.as_ref() else {
        return Err(Error::invalid_config("exporter", "no exporter configured"));
    };
    // Without a transport feature there is no exporter to build, so the
    // provider cannot be constructed. This block must stay cfg-gated along
    // with the construction below: the `span_exporter` binding only exists
    // when a transport feature is enabled.
    #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
    {
        let _ = (tracing, exporter);
        return Err(Error::invalid_config(
            "exporter",
            "OTLP export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
        ));
    }
    #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
    {
        let span_exporter = crate::transport::build_span_exporter(exporter)?;
        Ok(SdkTracerProvider::builder()
            .with_resource(resource.clone())
            .with_sampler(sampler_from(&tracing.sampling))
            .with_batch_exporter(span_exporter)
            .build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ParentBased;

    /// A parent-based sampler with a distinct child per branch, so the
    /// recursive translation is exercised on every branch.
    fn full_parent_based() -> Sampling {
        Sampling::ParentBased(ParentBased {
            root: Box::new(Sampling::TraceIdRatio(0.5)),
            remote_parent_sampled: Box::new(Sampling::AlwaysOn),
            remote_parent_not_sampled: Box::new(Sampling::AlwaysOff),
            local_parent_sampled: Box::new(Sampling::AlwaysOn),
            local_parent_not_sampled: Box::new(Sampling::AlwaysOff),
        })
    }

    #[test]
    fn always_on_maps_to_always_on() {
        assert!(matches!(sampler_from(&Sampling::AlwaysOn), Sampler::AlwaysOn));
    }

    #[test]
    fn always_off_maps_to_always_off() {
        assert!(matches!(sampler_from(&Sampling::AlwaysOff), Sampler::AlwaysOff));
    }

    #[test]
    fn trace_id_ratio_maps_to_ratio_based() {
        assert!(matches!(
            sampler_from(&Sampling::TraceIdRatio(0.25)),
            Sampler::TraceIdRatioBased(_)
        ));
    }

    #[test]
    fn parent_based_maps_to_parent_based() {
        let sampler = sampler_from(&full_parent_based());
        assert!(matches!(sampler, Sampler::ParentBased(_)));
        assert_ne!(format!("{sampler:?}"), "");
    }
}

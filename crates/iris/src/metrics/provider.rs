//! Meter-provider construction: views and cardinality.
//!
//! [`provider_builder`] builds the SDK meter-provider builder with the
//! configured views applied, so views and the cardinality limit apply
//! identically to every reader — OTLP periodic export and the
//! Prometheus scrape reader alike.

use opentelemetry::Key;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::{Instrument, MeterProviderBuilder, SdkMeterProvider, Stream};

use crate::config::MetricsConfig;
use crate::config::signals::View;
use crate::error::{Error, Result};

/// Build a meter-provider builder with the configured views applied.
///
/// An invalid view fails here with [`Error::invalid_config`] naming the
/// view, instead of being silently dropped when the first instrument is
/// created: each view's stream is built here to validate its unit,
/// cardinality limit, and histogram bucket boundaries.
pub(crate) fn provider_builder(
    resource: Resource,
    config: &MetricsConfig,
) -> Result<MeterProviderBuilder> {
    let mut builder = SdkMeterProvider::builder().with_resource(resource);
    for view in effective_views(config) {
        view_to_stream(&view).map_err(|reason| Error::invalid_config("metrics view", reason))?;
        builder = builder.with_view(view_closure(view));
    }
    Ok(builder)
}

/// The views that take effect for a metrics config.
///
/// Every user view inherits the global cardinality limit when it does
/// not set its own. When no views are configured, the global limit (if
/// set) becomes one catch-all view; otherwise there are no views and the
/// SDK default of 2000 applies everywhere.
fn effective_views(config: &MetricsConfig) -> Vec<View> {
    if config.views.is_empty() {
        return match config.cardinality_limit {
            Some(limit) => vec![View::new().cardinality_limit(limit)],
            None => Vec::new(),
        };
    }
    config
        .views
        .iter()
        .map(|view| {
            let mut view = view.clone();
            if view.cardinality_limit.is_none() {
                view.cardinality_limit = config.cardinality_limit;
            }
            view
        })
        .collect()
}

/// Build the SDK stream for a view, applying its overrides. The stream
/// name, description, and unit fall back to the instrument's own values
/// when the view leaves them unset; that fallback happens in the SDK
/// pipeline, so this only sets what the view overrides.
fn view_to_stream(view: &View) -> std::result::Result<Stream, String> {
    let mut builder = Stream::builder();
    if let Some(name) = &view.rename {
        builder = builder.with_name(name.clone());
    }
    if let Some(description) = &view.description {
        builder = builder.with_description(description.clone());
    }
    if let Some(unit) = &view.unit {
        builder = builder.with_unit(unit.clone());
    }
    if let Some(aggregation) = &view.aggregation {
        builder = builder.with_aggregation(aggregation.clone());
    }
    if let Some(keys) = &view.attribute_keys {
        // The attribute allowlist needs the SDK's
        // `spec_unstable_metrics_views` feature, enabled by the `metrics`
        // cargo feature.
        builder =
            builder.with_allowed_attribute_keys(keys.iter().map(|key| Key::from(key.clone())));
    }
    if let Some(limit) = view.cardinality_limit {
        builder = builder.with_cardinality_limit(limit);
    }
    builder.build().map_err(|error| error.to_string())
}

/// Turn a view into the closure the SDK provider builder expects: it
/// matches by instrument name and kind, then builds the view's stream.
/// A stream that fails to build is treated as "view does not apply",
/// matching the SDK's own documented pattern; invalid views are already
/// rejected by [`provider_builder`], so that cannot happen for a
/// configured view.
fn view_closure(view: View) -> impl Fn(&Instrument) -> Option<Stream> + Send + Sync + 'static {
    move |instrument: &Instrument| {
        if let Some(name) = &view.name {
            if name != instrument.name() {
                return None;
            }
        }
        if let Some(kind) = view.kind {
            if kind != instrument.kind() {
                return None;
            }
        }
        view_to_stream(&view).ok()
    }
}

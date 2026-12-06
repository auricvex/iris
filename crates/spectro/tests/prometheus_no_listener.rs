//! Prometheus with the standalone listener disabled: init still
//! succeeds, the scraper still renders, but no socket is bound.
//!
//! One init test only: the global subscriber can only be initialized
//! once per process, and each test file is its own process.

#![cfg(all(feature = "metrics", feature = "prometheus"))]

use spectro::{Config, ExporterKind, MetricsConfig, PrometheusConfig};

#[test]
fn init_with_disabled_listener_has_scraper_but_no_socket() {
    let mut guard = Config::builder()
        .service_name("prometheus-no-listener-test")
        .metrics(MetricsConfig::builder().exporter_kind(ExporterKind::Prometheus).build())
        .prometheus(PrometheusConfig::builder().listener_enabled(false).build())
        .init()
        .expect("init with disabled listener succeeds");

    assert!(guard.prometheus_addr().is_none(), "no listener is running");
    let metrics = guard.metrics().expect("metrics enabled");
    metrics.counter("requests_total").add(1, &[]);
    let rendered = metrics.scraper().expect("scraper present").scrape().expect("scrape renders");
    assert!(rendered.body.contains("requests_total_total{"));
    assert!(rendered.body.trim_end().ends_with("# EOF"));

    guard.shutdown().expect("shutdown succeeds");
}

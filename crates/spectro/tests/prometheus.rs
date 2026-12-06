//! End-to-end Prometheus test: init with the Prometheus exporter,
//! record measurements, and scrape them through the standalone listener
//! and the mountable handler.
//!
//! One init test only: the global subscriber can only be initialized
//! once per process, and each test file is its own process.

#![cfg(all(feature = "metrics", feature = "prometheus"))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use opentelemetry::KeyValue;
use spectro::{Config, ExporterKind, MetricsConfig, PrometheusConfig, View};

/// GET one path from the listener and return the whole HTTP response.
///
/// Returns `Err` on any I/O failure; callers `expect` on it inside the
/// test, where `expect` is allowed (clippy's test allow-list does not
/// cover this helper itself).
fn get(addr: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

/// The rendered sample line for a metric family (the exporter appends
/// `_total` to monotonic sums and adds an `otel_scope_name` label).
fn sample_line<'a>(body: &'a str, family: &str) -> Option<&'a str> {
    body.lines().find(|line| line.starts_with(family) && !line.starts_with('#'))
}

#[test]
fn init_serves_prometheus_scrape_with_views() {
    let mut guard = Config::builder()
        .service_name("prometheus-test")
        .metrics(
            MetricsConfig::builder()
                .exporter_kind(ExporterKind::Prometheus)
                .view(
                    View::new()
                        .name("requests_total")
                        .rename("requests_renamed")
                        .attribute_keys(&["route"]),
                )
                .view(View::new().name("limited_counter").cardinality_limit(2))
                .build(),
        )
        .prometheus(
            PrometheusConfig::builder().listen_addr(SocketAddr::from(([127, 0, 0, 1], 0))).build(),
        )
        .init()
        .expect("init with prometheus succeeds");

    let addr = guard.prometheus_addr().expect("listener is running");
    assert_ne!(addr.port(), 0, "ephemeral port is resolved");

    let metrics = guard.metrics().expect("metrics enabled");
    metrics
        .counter("requests_total")
        .add(1, &[KeyValue::new("route", "/api"), KeyValue::new("method", "GET")]);
    let limited = metrics.counter("limited_counter");
    limited.add(1, &[KeyValue::new("id", "a")]);
    limited.add(1, &[KeyValue::new("id", "b")]);
    limited.add(1, &[KeyValue::new("id", "c")]);
    let _observed =
        metrics.observable_counter("observed_total", |observer| observer.observe(9, &[]));

    // Via the standalone listener.
    let response = get(addr, "/metrics").expect("read scrape");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "scrape is 200: {response}");
    assert!(response.contains("application/openmetrics-text"), "OpenMetrics content type");
    let renamed =
        sample_line(&response, "requests_renamed_total{").expect("renamed metric scraped");
    assert!(renamed.contains("route=\"/api\""), "renamed metric keeps route: {renamed}");
    assert!(renamed.ends_with(" 1"), "renamed metric value is 1: {renamed}");
    assert!(
        sample_line(&response, "requests_total{").is_none()
            && sample_line(&response, "requests_total ").is_none(),
        "original name not scraped"
    );
    assert!(!response.contains("method="), "dropped attribute not scraped");
    assert!(sample_line(&response, "limited_counter_total{").is_some(), "limited counter scraped");
    assert!(response.contains("otel_metric_overflow=\"true\""), "overflow point scraped");
    let observed = sample_line(&response, "observed_total_total{").expect("observable scraped");
    assert!(observed.ends_with(" 9"), "observable reports 9: {observed}");
    assert!(response.trim_end().ends_with("# EOF"), "OpenMetrics terminator");
    assert!(!response.contains("# {"), "no exemplars (SDK 0.33 has none)");

    // Unknown path is 404.
    let response = get(addr, "/other").expect("read 404");
    assert!(response.starts_with("HTTP/1.1 404 Not Found"), "unknown path is 404");

    // Via the mountable handler: the same body, with no network.
    let rendered = metrics.scraper().expect("scraper present").scrape().expect("scrape renders");
    assert_eq!(rendered.content_type, spectro::Scraper::CONTENT_TYPE);
    assert!(rendered.body.contains("requests_renamed_total{"));

    guard.shutdown().expect("shutdown succeeds");
    assert!(
        TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err(),
        "listener stops with shutdown"
    );
}

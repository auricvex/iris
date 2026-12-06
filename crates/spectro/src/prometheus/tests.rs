//! Unit tests for the Prometheus scrape endpoint: rendering through
//! the public [`super::Scraper`] built from a [`crate::metrics::Metrics`]
//! handle (no global subscriber, no network), plus the standalone
//! listener over a real socket on an ephemeral port.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry_sdk::Resource;

use super::{Listener, Scraper};
use crate::config::prometheus::PrometheusConfig;
use crate::config::{Config, ExporterKind, MetricsConfig, View};
use crate::metrics::Metrics;

/// Build a [`Metrics`] handle with the Prometheus exporter, without
/// initializing the global subscriber.
fn prometheus_metrics(config: &MetricsConfig) -> Metrics {
    let env = crate::env::read_env_from(&HashMap::new()).expect("empty env parses");
    let full = Config::builder()
        .service_name("prometheus-unit-test")
        .metrics(config.clone())
        .build_with_env(&env)
        .expect("config builds");
    Metrics::new(&full, Resource::builder().build()).expect("prometheus metrics build")
}

/// Build a [`Metrics`] handle with the given exporter kind.
fn metrics_with_kind(kind: ExporterKind) -> Metrics {
    let config = MetricsConfig::builder().exporter_kind(kind).build();
    let env = crate::env::read_env_from(&HashMap::new()).expect("empty env parses");
    let full = Config::builder()
        .service_name("prometheus-unit-test")
        .metrics(config)
        .build_with_env(&env)
        .expect("config builds");
    Metrics::new(&full, Resource::builder().build()).expect("metrics build")
}

/// The scraper for a default Prometheus metrics handle.
fn scraper() -> Scraper {
    metrics_with_kind(ExporterKind::Prometheus)
        .scraper()
        .expect("prometheus kind has a scraper")
        .clone()
}

/// Read one HTTP response (until the server closes the connection).
fn get(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect to listener");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("read timeout");
    stream.write_all(request.as_bytes()).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    response
}

/// The rendered sample line for a metric family: the exporter appends
/// `_total` to monotonic sums and adds an `otel_scope_name` label, so
/// assertions match the family prefix and the value, not the whole
/// line.
fn sample_line<'a>(body: &'a str, family: &str) -> Option<&'a str> {
    body.lines().find(|line| line.starts_with(family) && !line.starts_with('#'))
}

#[test]
fn scraper_renders_counter_gauge_histogram_and_observable() {
    let metrics = metrics_with_kind(ExporterKind::Prometheus);
    // The counter is described, so the render carries a `# HELP` line:
    // undescribed instruments render `# TYPE` and samples only.
    metrics
        .counter_builder("requests_total")
        .with_description("Total requests")
        .build()
        .add(3, &[KeyValue::new("route", "/api")]);
    metrics.gauge("queue_depth").record(7, &[]);
    metrics.histogram("request_duration").record(0.5, &[]);
    let _observed =
        metrics.observable_counter("observed_total", |observer| observer.observe(9, &[]));
    let response = metrics.scraper().expect("scraper present").scrape().expect("scrape renders");
    assert_eq!(response.content_type, Scraper::CONTENT_TYPE);
    assert!(response.body.contains("# HELP requests_total_total Total requests"));
    assert!(response.body.contains("# TYPE requests_total_total counter"));
    let requests =
        sample_line(&response.body, "requests_total_total{").expect("counter sample present");
    assert!(requests.contains("route=\"/api\""), "counter carries the route label: {requests}");
    assert!(requests.ends_with(" 3"), "counter sums to 3: {requests}");
    let queue = sample_line(&response.body, "queue_depth").expect("gauge sample present");
    assert!(queue.ends_with(" 7"), "gauge records 7: {queue}");
    let count =
        sample_line(&response.body, "request_duration_count").expect("histogram count present");
    assert!(count.ends_with(" 1"), "histogram counts 1: {count}");
    let observed =
        sample_line(&response.body, "observed_total_total{").expect("observable sample present");
    assert!(observed.ends_with(" 9"), "observable reports 9: {observed}");
    assert!(response.body.trim_end().ends_with("# EOF"), "OpenMetrics terminator present");
    // SDK 0.33 never attaches exemplars: no exemplar annotation appears.
    assert!(!response.body.contains("# {"), "no exemplars rendered");
}

#[test]
fn views_and_cardinality_apply_to_scrape() {
    let config = MetricsConfig::builder()
        .exporter_kind(ExporterKind::Prometheus)
        .view(
            View::new()
                .name("requests_total")
                .rename("requests_renamed")
                .attribute_keys(&["route"]),
        )
        .view(View::new().name("limited_counter").cardinality_limit(2))
        .build();
    let metrics = prometheus_metrics(&config);
    metrics
        .counter("requests_total")
        .add(1, &[KeyValue::new("route", "/api"), KeyValue::new("method", "GET")]);
    let limited = metrics.counter("limited_counter");
    limited.add(1, &[KeyValue::new("id", "a")]);
    limited.add(1, &[KeyValue::new("id", "b")]);
    limited.add(1, &[KeyValue::new("id", "c")]);
    let body = metrics.scraper().expect("scraper present").scrape().expect("scrape renders").body;
    let renamed = sample_line(&body, "requests_renamed_total{").expect("renamed metric scraped");
    assert!(renamed.contains("route=\"/api\""), "renamed metric keeps route: {renamed}");
    assert!(renamed.ends_with(" 1"), "renamed metric value is 1: {renamed}");
    assert!(
        sample_line(&body, "requests_total{").is_none()
            && sample_line(&body, "requests_total ").is_none(),
        "original name not scraped"
    );
    assert!(!body.contains("method="), "dropped attribute not scraped");
    assert!(sample_line(&body, "limited_counter_total{").is_some(), "limited counter scraped");
    assert!(body.contains("otel_metric_overflow=\"true\""), "overflow point scraped");
}

#[test]
fn console_metrics_have_no_scraper() {
    let metrics = metrics_with_kind(ExporterKind::Console);
    assert!(metrics.scraper().is_none(), "console export has nothing to scrape");
}

#[test]
fn listener_serves_metrics_and_rejects_other_requests() {
    let scraper = scraper();
    let config =
        PrometheusConfig::builder().listen_addr(SocketAddr::from(([127, 0, 0, 1], 0))).build();
    let listener = Listener::start(&scraper, &config).expect("listener starts");
    let addr = listener.local_addr();
    assert_ne!(addr.port(), 0, "ephemeral port is resolved");

    let response = get(addr, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "scrape is 200: {response}");
    assert!(response.contains("application/openmetrics-text"), "OpenMetrics content type");
    assert!(response.contains("# EOF"), "body ends with the OpenMetrics terminator");

    let response = get(addr, "GET /metrics?foo=bar HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "query string is ignored");

    let response = get(addr, "GET /other HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 404 Not Found"), "unknown path is 404: {response}");

    let response = get(addr, "POST /metrics HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 405 Method Not Allowed"), "non-GET is 405: {response}");

    listener.stop().expect("listener stops cleanly");
}

#[test]
fn listener_serves_a_custom_path() {
    let scraper = scraper();
    let config = PrometheusConfig::builder()
        .listen_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .path("/custom")
        .build();
    let listener = Listener::start(&scraper, &config).expect("listener starts");
    let addr = listener.local_addr();
    let response = get(addr, "GET /custom HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "custom path scrapes: {response}");
    let response = get(addr, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(response.starts_with("HTTP/1.1 404 Not Found"), "default path is 404 here");
    listener.stop().expect("listener stops cleanly");
}

#[test]
fn listener_stop_releases_the_port() {
    let scraper = scraper();
    let config =
        PrometheusConfig::builder().listen_addr(SocketAddr::from(([127, 0, 0, 1], 0))).build();
    let listener = Listener::start(&scraper, &config).expect("listener starts");
    let addr = listener.local_addr();
    listener.stop().expect("listener stops");
    assert!(std::net::TcpListener::bind(addr).is_ok(), "port {addr} is free after stop");
}

#[test]
fn listener_start_fails_on_a_taken_port() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port to take it");
    let addr = taken.local_addr().expect("taken port");
    let scraper = scraper();
    let config = PrometheusConfig::builder().listen_addr(addr).build();
    let error = Listener::start(&scraper, &config).expect_err("bind on a taken port fails");
    assert!(error.to_string().contains("prometheus listener bind"), "typed bind error: {error}");
}

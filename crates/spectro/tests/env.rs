//! End-to-end configuration tests through the public API.
//!
//! Environment-variable behaviour is covered by unit tests through the
//! deterministic `read_env_from` parser (see `src/env/`): this crate
//! forbids `unsafe` code and edition 2024 makes `std::env::set_var`
//! unsafe, so integration tests cannot mutate the process environment.
//! These tests exercise the same behaviour end to end through the
//! builder and `init()` instead.

use std::time::Duration;

use spectro::{
    Compression, Config, Error, Exporter, ExporterKind, TracingConfig, init_with_config,
};

/// The variable named by an `InvalidConfig` error, if it is one.
fn invalid_variable(err: &Error) -> Option<&'static str> {
    match err {
        Error::InvalidConfig { variable, .. } => Some(variable),
        _ => None,
    }
}

#[test]
fn full_builder_config_builds() {
    let config = Config::builder()
        .service_name("env-test-svc")
        .service_version("2.0.0")
        .environment("staging")
        .namespace("team-a")
        .attribute("custom.attr", "yes")
        .exporter(
            Exporter::builder()
                .endpoint("http://localhost:4318")
                .compression(Compression::Gzip)
                .header("x-team", "eng")
                .build(),
        )
        .tracing(
            TracingConfig::builder()
                .batch_schedule_delay(Duration::from_millis(1000))
                .batch_max_queue_size(1024)
                .batch_max_export_batch_size(256)
                .span_attribute_count_limit(64)
                .build(),
        )
        .build()
        .expect("a full builder config builds");
    let _ = config;
}

#[test]
fn disabled_signals_build() {
    Config::builder()
        .service_name("env-disabled")
        .disable_tracing()
        .disable_logging()
        .disable_metrics()
        .build()
        .expect("disabling every signal builds");
}

#[test]
fn out_of_range_ratio_is_rejected_at_init() {
    use spectro::{Sampling, TracingConfig};
    let bad = Config::builder()
        .service_name("env-bad-ratio")
        .tracing(TracingConfig::builder().sampling(Sampling::TraceIdRatio(2.0)).build())
        .build()
        .expect("build succeeds; init rejects the ratio");
    let err = init_with_config(bad).unwrap_err();
    // A builder-set ratio names the builder field, not the env var: the
    // env-var name is only used when the bad value came from the env.
    assert_eq!(invalid_variable(&err), Some("tracing.sampling"));
}

#[test]
fn per_signal_console_exporter_builds() {
    Config::builder()
        .service_name("env-console")
        .tracing(TracingConfig::builder().exporter_kind(ExporterKind::Console).build())
        .build()
        .expect("a per-signal console exporter builds");
}

/// The one init test in this file: the global subscriber can only be set
/// once per process. A full builder config with a console traces exporter
/// initializes, reports its service name, and shuts down cleanly.
#[test]
fn builder_config_reaches_init() {
    let builder = Config::builder().service_name("env-init-test");
    #[cfg(feature = "traces")]
    let builder =
        builder.tracing(TracingConfig::builder().exporter_kind(ExporterKind::Console).build());
    #[cfg(not(feature = "traces"))]
    let builder = builder.disable_tracing();
    #[cfg(not(feature = "logs"))]
    let builder = builder.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let builder = builder.disable_metrics();
    let mut guard = builder.init().expect("builder-driven console init succeeds");
    assert_eq!(guard.service_name(), "env-init-test");
    tracing::info!("hello from the env init test");
    guard.flush().expect("flush succeeds");
    guard.shutdown().expect("shutdown succeeds");
}

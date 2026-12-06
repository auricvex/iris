//! Resource detection tests through the public API: builder attributes,
//! the custom-detector hook, and init with every signal disabled.
//!
//! `OTEL_RESOURCE_ATTRIBUTES` / `OTEL_SDK_DISABLED` parsing is covered by
//! unit tests through the deterministic `read_env_from` parser (see
//! `src/env/`): this crate forbids `unsafe` code and edition 2024 makes
//! `std::env::set_var` unsafe, so integration tests cannot mutate the
//! process environment.

use spectro::Config;

#[test]
fn builder_attributes_and_detector_hook_build() {
    Config::builder()
        .service_name("resource-test")
        .attribute("custom.attr", "yes")
        .resource_detector(|| vec![("detected.attr".to_string(), "detected-value".to_string())])
        .build()
        .expect("builder attributes and a detector hook build");
}

#[test]
fn disabled_signals_build() {
    Config::builder()
        .service_name("resource-disabled")
        .disable_tracing()
        .disable_logging()
        .disable_metrics()
        .build()
        .expect("disabling every signal builds");
}

/// The one init test in this file: the global subscriber can only be set
/// once per process. With every signal disabled by the builder and a
/// detector hook attached, init succeeds and reports no metrics handle.
#[test]
fn disabled_signals_and_detector_hook_reach_init() {
    let mut guard = Config::builder()
        .service_name("resource-init-test")
        .disable_tracing()
        .disable_logging()
        .disable_metrics()
        .resource_detector(|| vec![("detected.attr".to_string(), "detected-value".to_string())])
        .init()
        .expect("init with all signals disabled succeeds");
    assert_eq!(guard.service_name(), "resource-init-test");
    #[cfg(feature = "metrics")]
    assert!(guard.metrics().is_none(), "metrics are disabled");
    guard.shutdown().expect("shutdown succeeds");
}

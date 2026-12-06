//! Console-only init lifecycle test.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process. With no endpoint
//! configured, init succeeds with console-only output — no providers are
//! built, so `metrics()` is `None` and shutdown is trivially `Ok`.

use spectro::{Config, Error};
#[cfg(feature = "traces")]
use spectro::{Sampling, TracingConfig, init_with_config};

#[test]
fn console_only_lifecycle() {
    // A sampling ratio outside 0.0..=1.0 is rejected at init, before any
    // subscriber is installed.
    #[cfg(feature = "traces")]
    {
        let bad = Config::builder()
            .service_name("bad-ratio")
            .tracing(TracingConfig::builder().sampling(Sampling::TraceIdRatio(2.0)).build())
            .build()
            .expect("build succeeds; init rejects the ratio");
        assert!(matches!(init_with_config(bad), Err(Error::InvalidConfig { .. })));
    }

    #[allow(unused_mut)]
    let mut config = Config::builder().service_name("init-console-test");
    #[cfg(not(feature = "traces"))]
    let config = config.disable_tracing();
    #[cfg(not(feature = "logs"))]
    let config = config.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let config = config.disable_metrics();
    let mut guard = config.init().expect("console-only init succeeds");

    assert_eq!(guard.service_name(), "init-console-test");
    #[cfg(feature = "metrics")]
    assert!(guard.metrics().is_none());

    tracing::info!("hello from the init test");
    guard.flush().expect("flush succeeds");
    guard.shutdown().expect("shutdown succeeds");
    guard.shutdown().expect("second shutdown is a no-op");

    // The global subscriber stays set even after shutdown: a second init
    // is an error, never a panic. The probe config disables the signals so
    // it reaches the subscriber check instead of the missing-feature check
    // when the signal features are off.
    let second = Config::builder().service_name("second");
    #[cfg(not(feature = "traces"))]
    let second = second.disable_tracing();
    #[cfg(not(feature = "logs"))]
    let second = second.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let second = second.disable_metrics();
    assert!(matches!(second.init(), Err(Error::SubscriberAlreadySet)));
}

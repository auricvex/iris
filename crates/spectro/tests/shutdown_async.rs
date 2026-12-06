//! Async shutdown test: `shutdown_async` moves the blocking shutdown onto
//! `spawn_blocking`, so it works from inside a tokio runtime.

#![cfg(feature = "tokio")]

use spectro::Config;

#[tokio::test]
async fn shutdown_async_console_only() {
    #[allow(unused_mut)]
    let mut config = Config::builder().service_name("shutdown-async-test");
    #[cfg(not(feature = "traces"))]
    let config = config.disable_tracing();
    #[cfg(not(feature = "logs"))]
    let config = config.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let config = config.disable_metrics();
    let mut guard = config.init().expect("init succeeds");
    guard.shutdown_async().await.expect("shutdown_async succeeds");
    guard.shutdown_async().await.expect("second shutdown_async is a no-op");
}

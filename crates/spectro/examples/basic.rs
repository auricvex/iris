//! Basic usage: initialize spectro, emit a log and a metric, shut down.
//!
//! Run with `cargo run -p spectro --example basic`.
//! With no endpoint configured this is console-only: nothing is exported.
//! Set `OTEL_EXPORTER_OTLP_ENDPOINT` to send to a collector.

use spectro::Config;

/// Initialize spectro, log once, count once, shut down.
#[allow(clippy::print_stdout)]
fn main() -> Result<(), spectro::Error> {
    let mut guard = Config::builder()
        .service_name("basic-example")
        .service_version("0.1.0")
        .environment("development")
        .allow_crate("basic")
        .init()?;

    tracing::info!("Hello from basic-example!");

    #[cfg(feature = "metrics")]
    if let Some(metrics) = guard.metrics() {
        metrics.counter("example_runs_total").add(1, &[]);
    }

    println!("initialized ({})", guard.service_name());
    guard.shutdown()?;
    Ok(())
}

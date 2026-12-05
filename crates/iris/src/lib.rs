//! Modern, modular observability helpers for Rust.
//!
//! iris wraps the official OpenTelemetry Rust SDK (0.33.x, pinned exactly)
//! behind one-call initialization: traces, metrics, and logs over OTLP,
//! with sane defaults a beginner cannot get wrong and knobs an operator
//! can reach. It never re-implements the SDK — it adds init, config,
//! bridges, and guardrails around it.
//!
//! # Quick start
//!
//! ```rust
//! use iris::Config;
//!
//! let builder = Config::builder()
//!     .service_name("my-service")
//!     .service_version("1.0.0")
//!     .environment("production")
//!     .allow_crate("my_service");
//! // Without its feature, a signal is rejected at init, so this example
//! // disables any signal whose feature is off (hidden lines, so the
//! // rendered example shows the default-feature form).
//! # #[cfg(not(feature = "traces"))]
//! # let builder = builder.disable_tracing();
//! # #[cfg(not(feature = "logs"))]
//! # let builder = builder.disable_logging();
//! # #[cfg(not(feature = "metrics"))]
//! # let builder = builder.disable_metrics();
//! let mut guard = builder.init()?;
//!
//! tracing::info!("Hello from my-service!");
//!
//! // Metrics, only if metrics are enabled and an endpoint is set.
//! # #[cfg(feature = "metrics")]
//! if let Some(metrics) = guard.metrics() {
//!     metrics.counter("requests_total").add(1, &[]);
//! }
//!
//! guard.shutdown()?;
//! # Ok::<(), iris::Error>(())
//! ```
//!
//! # Sending is opt-in
//!
//! iris sends nothing until an OTLP endpoint is set — on the builder, or
//! via `OTEL_EXPORTER_OTLP_ENDPOINT`. With no endpoint, initialization
//! still succeeds with console-only output and logs one clear line saying
//! telemetry is not being exported. Nothing is ever sent to the spec's
//! `localhost:4318` default silently.
//!
//! # Configuration
//!
//! Precedence is builder > environment variables > defaults. The builder
//! takes a [`Config`], the environment takes the standard `OTEL_*`
//! variables (a config file loader arrives in v1.1), and the defaults are
//! all three signals over OTLP/HTTP+protobuf.
//!
//! # Features
//!
//! The default features are `traces`, `logs`, `metrics`, and `otlp-http`
//! — all three signals over OTLP/HTTP+protobuf, with no async runtime
//! required. `otlp-grpc` and `otlp-json` are opt-in transports; `tokio`
//! adds [`Guard::shutdown_async`]. `--no-default-features` still builds.
//!
//! # Layout
//!
//! `lib.rs` is a facade: docs plus re-exports. The real code lives in one
//! module per concern (`config`, `transport`, `tracing`, `metrics`,
//! `logs`, `span`, `filter`, `redaction`, `guard`, `init`), and a crate is
//! only split out when a trigger fires (see `AGENTS.md` §9).

pub mod config;
pub(crate) mod env;
pub mod error;
pub mod filter;
pub mod guard;
pub(crate) mod init;
#[cfg(feature = "traces")]
#[macro_use]
pub mod macros;
#[cfg(feature = "logs")]
pub(crate) mod logs;
#[cfg(feature = "metrics")]
pub mod metrics;
pub mod redaction;
#[cfg(feature = "traces")]
pub mod span;
#[cfg(feature = "traces")]
pub(crate) mod tracing;
#[cfg(all(
    any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"),
    any(feature = "traces", feature = "logs", feature = "metrics"),
))]
pub(crate) mod transport;

// Re-export the OpenTelemetry API crate, so users never need to depend on
// it directly to name the types in iris's public API (meters,
// instruments, `KeyValue`).
pub use config::{
    Config, ConfigBuilder, Credentials, Exporter, ExporterBuilder, Format, Level, LogsConfig,
    LogsConfigBuilder, MetricsConfig, MetricsConfigBuilder, ParentBased, Protocol, Sampling,
    TracingConfig, TracingConfigBuilder,
};
pub use error::{Error, Result};
pub use filter::FilterBuilder;
pub use guard::Guard;
pub use init::init_with_config;
#[cfg(feature = "metrics")]
pub use metrics::Metrics;
pub use opentelemetry;
pub use redaction::Redactor;
#[cfg(feature = "traces")]
pub use span::{InstrumentedResult, SpanExt, TimingContext};

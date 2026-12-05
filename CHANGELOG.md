# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- MS1 foundation (issues #1–#4, #17): single-crate layout
  (`crates/iris`) with `Config` / `ConfigBuilder` / `Guard` / `Error`,
  sync `init()`, and the OpenTelemetry Rust SDK 0.33.1 pinned exactly.
- One-call `init()` + builder returning a shutdown `Guard`: idempotent
  sync `shutdown()`, `shutdown_async()` behind the `tokio` feature,
  `flush()` across all three providers, best-effort flush on drop, and
  `Err(Error::SubscriberAlreadySet)` on a second `init()` instead of a
  panic.
- Traces, metrics, and logs, each independently enableable; OTLP/HTTP
  +protobuf by default (no tokio required), OTLP/gRPC and OTLP/HTTP+JSON
  as features.
- `tracing` bridge (`#[instrument]` works unchanged) and `log` bridge,
  with `tracing-opentelemetry` 0.34.0 paired by iris.
- `SpanExt`, `InstrumentedResult`, `TimingContext`, `try_record!` /
  `try_record_return!`, and `FilterBuilder`, carried over from otel-rs.
- `Redactor` trait (built-in patterns arrive in v1.1).
- Send-nothing-until-an-endpoint-is-set: with no endpoint configured,
  init succeeds with console-only output and logs one clear line.
- Full `ParentBased` sampling with all five branches configurable.
- Doc examples that run, unit tests, and integration tests including an
  end-to-end init test against a fake OTLP/HTTP collector.
- Repo topics: rust, observability, opentelemetry, tracing, metrics,
  logging.

### MS3 signals complete (issues #15, #18, #14)

- Metrics instruments: counters, gauges, histograms, up-down counters
  (u64/i64/f64), observable variants with callbacks, `*_builder`
  constructors for units and descriptions, named meters, and `Bound`
  handles that cache a fixed attribute set for hot paths.
- Views (`View`, `MetricsConfigBuilder::view`) with instrument
  selection, rename, attribute keys, aggregation, and per-stream
  cardinality limit (default 2000; overflow folds into one point
  marked `otel.metric.overflow=true`).
- `metrics`-crate recorder bridge (`MetricsRecorder`,
  `Metrics::install_metrics_recorder`); `metrics` 0.25.1 (MIT) added
  as a dependency. Exemplars: SDK 0.33 has no exemplar-filter API and
  exports none — documented, no filter option shipped.
- Structured JSON logs by default when stdout is not a TTY, pretty on
  a TTY; an explicitly configured `Format` always wins. Every JSON line
  carries `trace_id` and `span_id` inside a span.
- Error recording: `record_error` sets span status Error, adds a real
  OTel `exception` event, and sets the `error.type` attribute;
  `SpanExt`, `InstrumentedResult`, and the `try_record!` macros
  delegate to it. The old `tracing::error!` event is removed (it
  duplicated the exception). Span-event limit (128) verified enforced
  by the SDK.
- `spec_unstable_metrics_views` enabled for the `metrics` feature
  (the only way to get allowed-attribute-keys Views in SDK 0.33).

### MS2 configuration (issues #5–#8)

- Full `OTEL_*` env-var set with builder > env > defaults precedence
  and typed `Error::InvalidConfig` naming the bad variable: identity
  (`OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES`,
  `OTEL_SDK_DISABLED`), generic + per-signal OTLP exporter settings
  (endpoint, headers, protocol, timeout, compression), signal
  selection (`OTEL_{TRACES,METRICS,LOGS}_EXPORTER`: `otlp` / `console` /
  `none`, plus `prometheus` for metrics), sampling, propagation,
  batching, metric interval, and span limits. `RUST_LOG` still only
  filters logs/console output.
- Sampling: `parentbased_always_off` and a custom `ShouldSample` hook
  (`TracingConfigBuilder::custom_sampler`); `jaeger_remote` /
  `parentbased_jaeger_remote` are rejected with a typed error, and
  sampler ratios are validated to `0.0..=1.0` at parse time.
  `ShouldSample`, `SamplingResult`, and `SamplingDecision` are
  re-exported from the iris root.
- Propagation: default W3C TraceContext + Baggage composite, with
  opt-in legacy B3 / B3-multi / Jaeger / X-Ray (Jaeger ported in-crate —
  upstream has no 0.33-compatible release); baggage limits (8192 bytes,
  64 entries) enforced by the SDK on extraction.
- Resource detection: env, host, OS, process, container, and Kubernetes
  detectors on by default (best-effort, never failing init);
  `service.instance.id` generated (UUID v4) when unset; a
  `ConfigBuilder::resource_detector` hook for extra attributes. No cloud
  detectors (Collector-side, N5).
- `Compression` (`gzip` / `none`) and `ExporterKind` (`otlp` / `console` /
  `none` / `prometheus`) types; per-signal exporter overrides; gzip
  support enabled for HTTP and gRPC transports.
- Known gaps (documented in the README): `OTEL_BLRP_EXPORT_TIMEOUT`,
  `OTEL_METRIC_EXPORT_TIMEOUT`,
  `OTEL_SPAN_ATTRIBUTE_VALUE_LENGTH_LIMIT`, and
  `OTEL_METRICS_EXEMPLAR_FILTER` are validated but not wired (SDK 0.33
  exposes no API for them); `OTEL_BSP_EXPORT_TIMEOUT` and
  `OTEL_BSP_MAX_CONCURRENT_EXPORTS` are validated but not applied (their
  setters are gated behind the SDK's experimental async-runtime batch
  processor). OTLP/gRPC requires a running Tokio runtime at
  exporter-build time — without one `init()` fails with a typed error
  instead of panicking.

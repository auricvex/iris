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

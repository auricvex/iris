# iris

Modern, modular observability helpers for Rust — traces, metrics, and
logs via OTLP, behind one-call initialization.

iris wraps the official OpenTelemetry Rust SDK (0.33.x, pinned exactly)
instead of re-implementing it. One call sets up all three signals with
sane defaults a beginner cannot get wrong, and knobs an operator can
reach: per-signal enable/disable, OTLP/HTTP by default with gRPC and
HTTP/JSON as features, full `OTEL_*` env support, spec sampling and
propagation, resource detection, visible export errors, and a shutdown
that never loses the final batch or deadlocks.

## Layout

| Path | Role |
|---|---|
| `Cargo.toml` | Workspace root: shared version, edition, MSRV, license, dependencies, lints. No `[package]`. |
| `crates/iris` | The library: the only publishable crate to start. |
| `crates/iris/src/lib.rs` | Facade only: crate docs + re-exports. |
| `crates/iris/src/config.rs` | `Config`, `ConfigBuilder`, `Exporter`, `Sampling`, and friends. |
| `crates/iris/src/error.rs` | Typed `Error` enum (thiserror). |
| `crates/iris/src/guard.rs` | `Guard`: flush, sync shutdown, async shutdown, drop. |
| `crates/iris/src/init.rs` | `init_with_config` and `ConfigBuilder::init`. |
| `crates/iris/src/transport.rs` | OTLP exporter construction (HTTP, gRPC, JSON). |
| `crates/iris/src/tracing.rs` | Tracer provider and sampling. |
| `crates/iris/src/metrics.rs` | `Metrics` handle and instruments. |
| `crates/iris/src/logs.rs` | Logger provider. |
| `crates/iris/src/span.rs` | `SpanExt`, `InstrumentedResult`, `TimingContext`. |
| `crates/iris/src/filter.rs` | `EnvFilter` building, `FilterBuilder`. |
| `crates/iris/src/redaction.rs` | `Redactor` trait (built-ins arrive in v1.1). |
| `crates/iris/tests/` | Integration tests, through the public API. |
| `crates/iris/examples/` | Runnable usage examples. |

Dependencies are declared once in the root `Cargo.toml`
`[workspace.dependencies]` and inherited by member crates. Features are
configured there only.

## Requirements

- Rust 1.85+ (MSRV, see `clippy.toml`) — the edition-2024 minimum,
  deliberately lower than current stable so the library stays usable on
  older toolchains
- Nightly toolchain with rustfmt, for formatting (`rustfmt.toml` enables
  unstable options)
- [`just`](https://github.com/casey/just) — the task runner

## Getting started

```bash
git clone https://github.com/auricvex/iris.git
cd iris

just setup        # toolchains, clippy
just ci           # full verification gate: fmt-check, clippy, test, doc
just build        # build the whole workspace
cargo run -p iris --example basic
```

## Usage

```rust
use iris::Config;

let mut guard = Config::builder()
    .service_name("my-service")
    .service_version("1.0.0")
    .environment("production")
    .exporter(
        iris::Exporter::builder()
            .endpoint("https://otel.example.com:4318")
            .bearer_token("...")
            .build(),
    )
    .tracing(
        iris::TracingConfig::builder()
            .sampling(iris::Sampling::trace_id_ratio(0.1))
            .build(),
    )
    .allow_crate("my_service")
    .init()?;

tracing::info!("Hello from my-service!");

if let Some(metrics) = guard.metrics() {
    metrics.counter("requests_total").add(1, &[]);
}

guard.shutdown()?;
```

`init()` is synchronous: the default path needs no async runtime. With
no endpoint configured, init still succeeds with console-only output and
logs one clear line saying telemetry is not being exported — iris never
sends anything to the spec's `localhost:4318` default silently. A second
`init()` returns `Err(Error::SubscriberAlreadySet)` instead of panicking.

See the crate docs (`cargo doc --open`) for the full API.

## Features

| Feature | Default | Enables |
|---|---|---|
| `traces` | yes | Trace export, `tracing-opentelemetry` layer |
| `logs` | yes | Log export via OTLP, appender bridge |
| `metrics` | yes | Metrics export, OTel instruments |
| `otlp-http` | yes | OTLP/HTTP+protobuf, blocking reqwest, no tokio |
| `otlp-grpc` | no | OTLP/gRPC via tonic (pulls tokio) |
| `otlp-json` | no | OTLP/HTTP+JSON |
| `tokio` | no | `shutdown_async`, gRPC runtime support |

`--no-default-features` still builds.

## Configuration

Precedence is builder > environment variables > defaults. The
environment takes the standard `OTEL_*` variables
(`OTEL_SERVICE_NAME`, `OTEL_EXPORTER_OTLP_ENDPOINT`,
`OTEL_EXPORTER_OTLP_PROTOCOL`, `OTEL_EXPORTER_OTLP_HEADERS`,
`OTEL_EXPORTER_OTLP_TIMEOUT`, `OTEL_TRACES_SAMPLER` and
`OTEL_TRACES_SAMPLER_ARG` in this milestone; the full set arrives in
MS2). Bad values fail `build()`/`init()` with a typed error naming the
variable — never a panic, never silently sampling everything.

`RUST_LOG` filters logs and console output only; the sampler filters
traces. The two never empty each other.

## Development

- `just ci` is the gate: formatting (nightly rustfmt), clippy (pedantic,
  deny-level), tests, and docs. Everything must pass.
- `just audit` — audit dependencies against the RustSec advisory DB.
- `just licenses` — check dependency licenses against `deny.toml`
  (cargo-deny). New dependencies must pass it; see `AGENTS.md` §8.
- `just semver-checks` — check for breaking API changes against the last
  published release (needs a published baseline).
- `just publish` — dry-run a crates.io publish; it never publishes for real.
- `just fmt` / `just clippy-fix` — auto-fix formatting and clippy findings.
- Files stay at or under 350 code lines. No `unwrap()`, `expect()`,
  `panic!`, or `println!` in production code. Public items must be
  documented, and doc examples must run (never `ignore`). See `AGENTS.md`
  for the binding rules.
- `Cargo.lock` is committed deliberately, so CI, the MSRV check, and
  Dependabot all resolve against the same versions.

## CI

One workflow per stage in `.github/workflows/`: Check (format, clippy,
check, licenses, plus an MSRV job on Rust 1.85), Test, Docs, Audit, and
Release. Dependabot updates cargo and GitHub Actions dependencies weekly.

## Publishing

Releases go through `.github/workflows/release.yml`: manual dispatch with
a version, or a push of a `v*` tag. It verifies the version matches the
workspace version, runs tests and clippy, runs `cargo package`, publishes
each publishable member to crates.io in dependency order, and creates the
GitHub Release. It needs a `CARGO_REGISTRY_TOKEN` secret
(a crates.io API token), added when publishing becomes real (MS6). See
`AGENTS.md` §11 for the version-bump procedure: workspace version,
`CHANGELOG.md`, and tag, in one commit.

## Scaling

The workspace starts with one lib crate, and that is the standard shape —
not a placeholder. Split a crate only when a trigger fires: one crate
passes ~3,000 lines, you need a proc-macro, you need a `no-std` core, a
subsystem pulls in a heavy dependency most users should not pay for, or
release cadences genuinely diverge. Never split by file count alone, by
layer, or to hide a messy module. The full rules — when to split, when
not to, and the six steps for doing it — are in `AGENTS.md` §9.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Please read the
[Code of Conduct](CODE_OF_CONDUCT.md) before contributing.

## Security

See [SECURITY.md](SECURITY.md). Do not open a public issue for a
vulnerability; use private vulnerability reporting or email.

## License

Dual-licensed under MIT or Apache-2.0, at your option: see
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

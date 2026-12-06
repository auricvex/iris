# `allow_crate`: why it has no effect on console/file output, and the fix options

Status: **implemented** 2026-12-06 (pre-1.0, Option A, at Ade's decision).
`base_layers` / `file_appender_layer` wrap each fmt layer with
`.with_filter(build_env_filter(config))`, the sibling `EnvFilter` is
gone, and `spectro` + `opentelemetry_sdk` are allow-listed by default in
`build_env_filter`. The analysis below is kept as the decision record.
Written 2026-12-06 (spectro MS5, M10).

## What `allow_crate` is supposed to do

`Config::builder().allow_crate("my_service")` (and `allow_crates` /
`custom_filter`, `log_level`) builds an allow-list: only the named
crates emit logs, at the configured level. The builder stores the names
in `Config::allowed_crates` (`crates/spectro/src/config/builder.rs`), and
`filter::build_env_filter` (`crates/spectro/src/filter.rs`) turns them into
a `tracing_subscriber::filter::EnvFilter`:

1. default directive `off` — everything silenced;
2. one `{crate}={level}` directive per allowed crate;
3. any `custom_filters` directives, last;
4. `RUST_LOG`, when set, takes full precedence over the built string.

The public promise is visible in the crate docs (`lib.rs` example uses
`.allow_crate("my_service")`).

## Current state: the option has no observable effect

`init_with_config` (`crates/spectro/src/init.rs`) builds the subscriber as

```rust
let mut layers = base_layers(&config);          // [EnvFilter, console fmt layer]
let file_appender = file_appender_layer(&config, &mut layers)?; // + file fmt layer
// ... then the OpenTelemetry span layer and the log bridge are pushed
tracing_subscriber::registry().with(layers).try_init()
```

so the `EnvFilter` is one element of a `Vec<Box<dyn Layer>>` alongside
the fmt layers. In exactly this composition the filter cannot gate
anything, verified empirically 2026-12-06 against tracing-subscriber
0.3.23:

- A `Vec<L>` layer's `register_callsite` returns the **maximum**
  interest across its elements. The fmt layer returns
  `Interest::always()`, so a callsite is enabled regardless of what the
  `EnvFilter` says, and the filter's per-callsite `enabled()` is never
  the deciding vote.
- `Dispatch::event` does call `event_enabled`, but `EnvFilter` does not
  override it (the default returns true), so the event still reaches
  every layer.
- Probe result: with the `Vec` composition, an event from a
  **blocked** crate reached the fmt layer, and a span from a blocked
  crate was seen by the sibling (OTel) layers. With nested `.with()`
  calls the same filter *did* block the event, and a per-layer
  `.with_filter(filter)` composition *did* block it.

Consequence: today, `allow_crate` changes nothing observable — not
console output, not file output, and not span export. A user who sets
`allow_crate("my_service")` expecting only `my_service` logs still sees
every crate's logs on the console and in the file. That is a bug in the
option, not in the filter itself.

## Option A — per-layer filtering (recommended)

Wrap each fmt/file layer with the filter, and leave the OTel layers
unfiltered:

```rust
// in base_layers / file_appender_layer
fmt::layer().with_filter(build_env_filter(config))
// (one clone of the filter per fmt layer)
```

### What it changes

- Console and file output become filtered by `allow_crate` /
  `RUST_LOG`, as documented. Spans and the log bridge are untouched:
  sampling still decides traces (design principle 4), and every
  event still reaches the OTel log processor.
- `RUST_LOG` keeps working — it builds the same `EnvFilter`, now
  actually applied to the fmt layers.

### What breaks for existing users

- Console/file output that is currently **unfiltered becomes
  filtered**. Dependency logs disappear unless allowed: `hyper`,
  `tonic`, `reqwest`, `h2`, and anything else the process pulls in.
  Anyone who today relies on seeing those lines (for example while
  debugging a failing export) loses them until they add an
  `allow_crate` for the dependency.
- spectro's own lines are affected too. The "Observability initialized"
  line has target `spectro`, and the SDK's internal logs have target
  `opentelemetry_sdk` — including the `BatchSpanProcessor.SpansDropped`
  / `BatchLogProcessor.LogsDropped` shutdown events that MS5's
  log-only drop-count surfacing depends on. If neither crate is
  allowed, both go silent. **The fix must therefore allow-list `spectro`
  and `opentelemetry_sdk` by default** (or document that users must
  allow them), otherwise the fix silences spectro's own startup line and
  the drop events the shutdown test asserts on.
- Users who already set `allow_crate` expecting filtering finally get
  it — which is the fix, but it is also a visible change for them if
  they had grown used to the unfiltered output.

### Verification for this option

A test with a capturing writer on the fmt layer: an event from a
blocked crate must not reach it, an event from an allowed crate must,
and a span from a blocked crate must still export (the OTel layer is
unfiltered).

## Option B — filter as the outermost layer (global gating)

Restructure the subscriber so the filter gates the whole thing, for
example nested `.with()` calls instead of one `Vec`:

```rust
tracing_subscriber::registry()
    .with(fmt_layers_and_otel_layers)
    .with(build_env_filter(config))
```

### What it changes

Everything in Option A, **plus** spans and log-bridge events from
non-allowed crates are dropped: a span from a crate that is not
allowed never exports, and its log events never reach the OTel log
processor.

### What breaks for existing users

- All of Option A's breakage, plus trace coverage changes: spans from
  dependencies (for example the `tonic`/`hyper` spans around an export)
  stop exporting unless those crates are allowed. That contradicts the
  design principle that sampling — not the log filter — decides what
  traces are kept, and it makes `allow_crate` a tracing control as well
  as a logging control, which is not what its name or docs promise.
- The `log` bridge's max-level hint also changes, which affects `log`
  crate records before they reach the subscriber.

Option B is a bigger behavioural change for no additional benefit to
the stated problem (console/file output). Do not choose it unless Ade
explicitly wants `allow_crate` to gate spans too.

## Option C — do nothing (document the limitation)

Keep the current behaviour and document that `allow_crate` currently
has no effect on console/file output. Cost: a public, documented
builder option that does nothing is a bug by another name — every user
who configures it is misled, and the lib.rs example promises filtering
that does not happen. This is only defensible as a deliberate deferral
with the limitation written into the docs and the CHANGELOG, not as a
permanent state.

## Recommended decision path

1. **Ade decides**: Option A (per-layer filtering, logs only), with
   `spectro` and `opentelemetry_sdk` allow-listed by default so spectro's
   own startup line and the SDK's shutdown drop events stay visible.
   The decision is Ade's because the fix changes visible console/file
   output for every existing user.
2. Implement in `init/layers.rs` (`base_layers`, `file_appender_layer`):
   clone the `EnvFilter` onto each fmt layer with `.with_filter(...)`;
   keep the OTel span/log layers unfiltered. Add the two default
   allow-list entries in `build_env_filter` (or in the builder) with a
   comment citing this document and the MS5 drop-event dependency.
3. Add the capturing-writer test from Option A, and a test that
   `RUST_LOG` still overrides.
4. Ship with a CHANGELOG entry under a minor release: "`allow_crate`
   now filters console and file output as documented; dependency logs
   are hidden unless allowed; `spectro` and `opentelemetry_sdk` stay
   visible by default." Users who want the old unfiltered output can
   set `RUST_LOG=trace` (full precedence) or allow the crates they
   need.

## References

- `crates/spectro/src/filter.rs` — `build_env_filter` (`off` + allowed
  crates + custom filters; `RUST_LOG` precedence) and `FilterBuilder`.
- `crates/spectro/src/init/layers.rs` — `base_layers` (the `Vec` the
  filter sits in) and `file_appender_layer`.
- `crates/spectro/src/init.rs` — `init_with_config`, the
  `.with(layers)` composition.
- `crates/spectro/src/config/builder.rs` — `allow_crate`, `allow_crates`,
  `custom_filter`, `log_level`.
- Probe (2026-12-06): `Vec` composition does not gate fmt layers or
  spans; nested `.with()` and per-layer `.with_filter(...)` do.
  tracing-subscriber 0.3.23 source: `Vec<L>::register_callsite`
  returns the maximum interest; `EnvFilter` does not override
  `event_enabled`.

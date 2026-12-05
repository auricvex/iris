# iris

A Rust workspace template for writing a library — a single publishable
crate to start, with the strict quality setup (formatting, pedantic clippy,
typed errors, docs, license and audit checks, per-stage CI) already wired
in, and written-down rules for growing it into a multi-crate workspace
when it actually needs to be one.

Rename it with [`scripts/rename.sh`](scripts/rename.sh) before you start:
`scripts/rename.sh my-cool-lib`.

## Layout

| Path | Role |
|---|---|
| `Cargo.toml` | Workspace root: shared version, edition, MSRV, license, dependencies, lints. No `[package]`. |
| `crates/iris` | The library: the only publishable crate to start. |
| `crates/iris/src/lib.rs` | Facade only: crate docs + re-exports. |
| `crates/iris/src/error.rs` | Typed `Error` enum (thiserror). |
| `crates/iris/src/greeting.rs` | One example feature: `greet()` builds a `Greeting`. |
| `crates/iris/tests/` | Integration tests, through the public API. |
| `crates/iris/examples/` | Runnable usage examples. |
| `scripts/rename.sh` | Rename the template to your crate name. |

Dependencies are declared once in the root `Cargo.toml`
`[workspace.dependencies]` and inherited by member crates. Features are
configured there only. The template starts with exactly one external
dependency: `thiserror`.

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
scripts/rename.sh my-cool-lib   # optional, but do it first

just setup        # toolchains, clippy
just ci           # full verification gate: fmt-check, clippy, test, doc
just build        # build the whole workspace
cargo run -p iris --example basic
```

## Usage

```rust
use iris::greet;

let greeting = greet("Ade")?;
assert_eq!(greeting.message(), "Hello, Ade!");
```

`greet` trims the name first and returns `Err(Error::EmptyName)` for an
empty or whitespace-only name — invalid input is a typed error, never a
panic. See the crate docs (`cargo doc --open`) for the full API.

## Renaming

The template is named `iris` everywhere — crate name,
docs, repository URL, and directory. Rename it in one step:

```bash
scripts/rename.sh my-cool-lib
```

That replaces the kebab-case name, the snake-case name
(`iris` → `my_cool_lib`), the title-case name, the
`auricvex/iris` repository path, and renames
`crates/iris` to `crates/my-cool-lib`. It refuses to run
with no argument or if the target directory already exists. Run it before
you add your own code, and run `just ci` after it.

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
(a crates.io API token). See `AGENTS.md` §11 for the version-bump
procedure: workspace version, `CHANGELOG.md`, and tag, in one commit.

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

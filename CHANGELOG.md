# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-05

### Added

- Initial release of the Rust library template: a workspace with a single
  publishable library crate (`rust-library-template`), with a small real
  API (`greet` / `Greeting` / `Error`) as the example feature.
- Strict quality setup inherited from the hexagonal template: nightly
  rustfmt, pedantic clippy with deny-level lints, `missing_docs` deny,
  `unsafe_code` forbid, `just ci` gate, cargo-deny license checks, and
  cargo-audit.
- MSRV 1.85 (the edition-2024 minimum), checked in CI.
- Per-stage GitHub workflows (Check, Test, Docs, Audit, Release) and
  Dependabot for cargo and GitHub Actions.
- `scripts/rename.sh` to rename the template to a new crate name.
- Scaling guidelines in `AGENTS.md` §9: when to split a crate, when not
  to, and how to do it.

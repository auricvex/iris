//! Console format selection: the auto-detection rule and the builder.
//!
//! The JSON line contents themselves (`trace_id`/`span_id` on every line
//! inside a span, omitted outside one) are covered by unit tests in
//! `src/init.rs`, which can build the fmt layer against a buffer. An
//! integration test through `init()` is not the right level here: the
//! global subscriber can only be installed once per process.

use spectro::config::level::resolve_format;
use spectro::{Config, Format};

#[test]
fn auto_format_is_pretty_on_a_tty_and_json_otherwise() {
    assert_eq!(resolve_format(true, None), Format::Pretty);
    assert_eq!(resolve_format(false, None), Format::Json);
}

#[test]
fn explicit_format_always_wins_over_auto_detection() {
    for format in [Format::Pretty, Format::Compact, Format::Json] {
        assert_eq!(resolve_format(true, Some(format)), format);
        assert_eq!(resolve_format(false, Some(format)), format);
    }
}

#[test]
fn builder_accepts_every_format() {
    for format in [Format::Pretty, Format::Compact, Format::Json] {
        let _config = Config::builder().output_format(format).build().expect("every format builds");
    }
    // No format set: the builder leaves it unset (auto-detect at init).
    let _config = Config::builder().build().expect("unset format builds");
}

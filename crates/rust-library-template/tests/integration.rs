//! Integration tests for the public API: what a downstream user sees.
//!
//! Unit tests inside `src/` cover the internals; these tests exercise the
//! crate exactly as a dependency would, through `rust_library_template`.

use rust_library_template::{Error, greet};

#[test]
fn greet_returns_a_greeting_for_a_name() {
    let greeting = greet("Ade").unwrap();
    assert_eq!(greeting.name(), "Ade");
    assert_eq!(greeting.message(), "Hello, Ade!");
}

#[test]
fn greet_trims_surrounding_whitespace() {
    let greeting = greet("  Ade  ").unwrap();
    assert_eq!(greeting.name(), "Ade");
}

#[test]
fn greet_rejects_an_empty_name() {
    assert_eq!(greet(""), Err(Error::EmptyName));
}

#[test]
fn greet_rejects_a_whitespace_only_name() {
    assert_eq!(greet("   "), Err(Error::EmptyName));
}

#[test]
fn greeting_display_shows_the_message() {
    let greeting = greet("Ade").unwrap();
    assert_eq!(greeting.to_string(), "Hello, Ade!");
}

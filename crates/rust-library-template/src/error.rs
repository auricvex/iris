//! Typed errors returned by this library.
//!
//! Failures are modelled as types, never as panics or stringly-typed
//! errors: callers match on [`enum@Error`] and decide what to do. Add a variant
//! here — with a doc comment — whenever a public function gains a new
//! failure mode.

use thiserror::Error;

/// Errors that can occur when building a [`Greeting`](crate::Greeting).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    /// The supplied name was empty, or contained only whitespace, after
    /// trimming.
    #[error("name must not be empty")]
    EmptyName,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_name_displays_its_message() {
        assert_eq!(Error::EmptyName.to_string(), "name must not be empty");
    }
}

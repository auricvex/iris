//! Greeting construction.
//!
//! This module is the template's example feature: one small, well-tested
//! piece of behaviour, with its own module, its own tests, and a doc
//! example that actually runs. A new feature in a real library follows
//! the same shape — a new module, not a new crate (see `AGENTS.md` §9).

use std::fmt;

use crate::Error;

/// A greeting addressed to a single person.
///
/// The greeting is built by [`greet`]: the stored name is the trimmed
/// input, and the message is always `Hello, {name}!`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
    /// The name the greeting is addressed to, with surrounding whitespace
    /// removed.
    name: String,
    /// The full greeting message, `Hello, {name}!`.
    message: String,
}

impl Greeting {
    /// The name the greeting is addressed to, with surrounding whitespace
    /// removed.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The full greeting message, `Hello, {name}!`.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Greeting {
    /// Formats the greeting as its message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Build a greeting for `name`.
///
/// The name is trimmed first; surrounding whitespace is not part of the
/// greeting.
///
/// # Errors
///
/// Returns [`Error::EmptyName`] when `name` is empty, or contains only
/// whitespace, after trimming.
///
/// # Examples
///
/// ```
/// use rust_library_template::greet;
///
/// let greeting = greet("Ade")?;
/// assert_eq!(greeting.message(), "Hello, Ade!");
/// # Ok::<(), rust_library_template::Error>(())
/// ```
pub fn greet(name: &str) -> Result<Greeting, Error> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Error::EmptyName);
    }
    Ok(Greeting { name: trimmed.to_owned(), message: format!("Hello, {trimmed}!") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greet_builds_a_greeting_for_a_name() {
        let greeting = greet("Ade").unwrap();
        assert_eq!(greeting.name(), "Ade");
        assert_eq!(greeting.message(), "Hello, Ade!");
        assert_eq!(greeting.to_string(), "Hello, Ade!");
    }

    #[test]
    fn greet_trims_surrounding_whitespace() {
        let greeting = greet("  Ade  ").unwrap();
        assert_eq!(greeting.name(), "Ade");
        assert_eq!(greeting.message(), "Hello, Ade!");
    }

    #[test]
    fn greet_rejects_an_empty_name() {
        assert_eq!(greet(""), Err(Error::EmptyName));
    }

    #[test]
    fn greet_rejects_a_whitespace_only_name() {
        assert_eq!(greet("   "), Err(Error::EmptyName));
    }
}

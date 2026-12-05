//! A Rust library template for building well-standardized, publishable
//! libraries.
//!
//! The public API is intentionally small: [`greet`] builds a [`Greeting`]
//! from a name, and [`Error`] describes the ways that can fail. Replace
//! this module with your own API, keeping the shape: `lib.rs` is a facade
//! that re-exports the public surface, and the real code lives in one
//! module per feature (see `AGENTS.md` §6).
//!
//! # Example
//!
//! ```
//! use rust_library_template::greet;
//!
//! let greeting = greet("Ade")?;
//! assert_eq!(greeting.message(), "Hello, Ade!");
//! # Ok::<(), rust_library_template::Error>(())
//! ```

pub mod error;
pub mod greeting;

pub use error::Error;
pub use greeting::{Greeting, greet};

//! Basic usage: build a greeting and print it.
//!
//! Run with `cargo run -p rust-library-template --example basic`.
//! The `#[allow]` below is the narrowest possible exception to the
//! workspace `print_stdout` deny: examples are allowed to print, library
//! code is not (see `AGENTS.md` §4).

use rust_library_template::greet;

/// Print a greeting for `Ade`.
#[allow(clippy::print_stdout)]
fn main() -> Result<(), rust_library_template::Error> {
    let greeting = greet("Ade")?;
    println!("{greeting}");
    Ok(())
}

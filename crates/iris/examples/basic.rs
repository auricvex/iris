//! Basic usage: build a greeting and print it.
//!
//! Run with `cargo run -p iris --example basic`.
//! The `#[allow]` below is the narrowest possible exception to the
//! workspace `print_stdout` deny: examples are allowed to print, library
//! code is not (see `AGENTS.md` §4).

use iris::greet;

/// Print a greeting for `Ade`.
#[allow(clippy::print_stdout)]
fn main() -> Result<(), iris::Error> {
    let greeting = greet("Ade")?;
    println!("{greeting}");
    Ok(())
}

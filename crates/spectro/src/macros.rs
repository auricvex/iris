//! Convenience macros for instrumented operations.

/// Records any error from an expression to the current span.
///
/// Returns the `Result` unchanged — useful for one-liners where you
/// want error tracking without verbose handling.
///
/// # Example
///
/// ```rust
/// use spectro::try_record;
///
/// #[tracing::instrument]
/// fn my_fn() -> Result<String, std::io::Error> {
///     let value = try_record!(Ok::<String, std::io::Error>("done".to_string()));
///     Ok(value?)
/// }
///
/// // With no subscriber installed the span is disabled, so recording is
/// // a no-op and the value passes through.
/// assert!(my_fn().is_ok());
/// ```
#[macro_export]
macro_rules! try_record {
    ($expr:expr) => {{
        let result = $expr;
        if let Err(ref e) = result {
            use $crate::span::SpanExt;
            ::tracing::Span::current().record_error(e);
        }
        result
    }};
}

/// Records any error and early-returns on `Err` (like `?` with span recording).
///
/// # Example
///
/// ```rust
/// use spectro::try_record_return;
///
/// #[tracing::instrument]
/// fn my_fn() -> Result<String, std::io::Error> {
///     let value = try_record_return!(Ok::<String, std::io::Error>("done".to_string()));
///     Ok(format!("Got: {value}"))
/// }
///
/// // With no subscriber installed the span is disabled, so recording is
/// // a no-op and the value passes through.
/// assert!(matches!(my_fn(), Ok(value) if value == "Got: done"));
/// ```
#[macro_export]
macro_rules! try_record_return {
    ($expr:expr) => {{
        match $expr {
            Ok(val) => val,
            Err(e) => {
                use $crate::span::SpanExt;
                ::tracing::Span::current().record_error(&e);
                return Err(e.into());
            }
        }
    }};
}

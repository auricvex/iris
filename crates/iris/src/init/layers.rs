//! Subscriber layers: the always-present env filter and console fmt
//! layers, the file appender layer, and the JSON formatter that adds
//! the current span's trace and span IDs to every line.

use std::io::IsTerminal;

use tracing_subscriber::fmt::FmtContext;
use tracing_subscriber::fmt::format::{FormatEvent, JsonFields, Writer};
use tracing_subscriber::{Layer, Registry, fmt};

use crate::config::level::resolve_format;
use crate::config::{Config, Format};
use crate::error::Result;
use crate::filter::build_env_filter;

/// The always-present subscriber layers: the env filter and, when
/// enabled, the console fmt layer.
pub(crate) fn base_layers(config: &Config) -> Vec<Box<dyn Layer<Registry> + Send + Sync>> {
    let mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>> = Vec::new();
    layers.push(Box::new(build_env_filter(config)));

    if config.enable_console_output {
        // The console layer writes to stdout, so TTY detection reads
        // stdout: pretty for a human, JSON for a pipe or collector.
        let format = resolve_format(std::io::stdout().is_terminal(), config.output_format);
        match format {
            Format::Pretty => layers.push(Box::new(fmt::layer().pretty())),
            Format::Compact => layers.push(Box::new(fmt::layer())),
            Format::Json => layers.push(Box::new(
                fmt::layer().json().event_format(JsonWithTraceIds { inner: fmt::format::json() }),
            )),
        }
    }
    layers
}

/// Open the file appender and push its JSON layer, if configured.
///
/// Returns the appender — kept alive by the guard for flushing — or
/// `None` when no file appender is configured. The layer writes JSON
/// lines (with trace/span IDs, like the console JSON format) to
/// rolling daily files; see `crate::file_appender`.
///
/// # Errors
///
/// Returns an error when the appender cannot be built (for example a
/// missing directory or an unopenable log file).
pub(crate) fn file_appender_layer(
    config: &Config,
    layers: &mut Vec<Box<dyn Layer<Registry> + Send + Sync>>,
) -> Result<Option<crate::file_appender::FileAppender>> {
    let Some(file_config) = &config.file_appender else { return Ok(None) };
    let appender = crate::file_appender::FileAppender::new(file_config)?;
    let format = JsonWithTraceIds { inner: fmt::format::json() };
    let layer = fmt::layer().json().event_format(format).with_writer(appender.clone());
    layers.push(Box::new(layer.with_ansi(false)));
    Ok(Some(appender))
}

/// JSON console formatter that adds the current span's OpenTelemetry
/// `trace_id` and `span_id` to every line.
///
/// `tracing_subscriber`'s stock JSON formatter has no hook for extra
/// top-level keys, so this formats each event with it into a buffer and
/// inserts the two keys right after the opening `{`. The stock output
/// always starts with `{`; if it ever did not, the line is written
/// unchanged. When the event is outside any span — or the `traces`
/// feature is off — the keys are omitted entirely rather than emitted
/// as null.
///
/// The `FormatEvent` impl is concrete over `(Registry, JsonFields)`:
/// `base_layers` always boxes layers over `Registry`, so that is the
/// only composition this formatter ever needs. Make it generic if it is
/// ever reused in another composition.
#[derive(Debug)]
pub(crate) struct JsonWithTraceIds {
    pub(crate) inner: fmt::format::Format<fmt::format::Json>,
}

impl FormatEvent<Registry, JsonFields> for JsonWithTraceIds {
    fn format_event(
        &self,
        ctx: &FmtContext<'_, Registry, JsonFields>,
        mut writer: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        let mut line = String::new();
        self.inner.format_event(ctx, Writer::new(&mut line), event)?;
        // Insert only into a real JSON object (the stock output always
        // starts with `{`); otherwise write the line unchanged.
        if let Some((trace_id, span_id)) = current_span_context().filter(|_| line.starts_with('{'))
        {
            line.insert_str(1, &format!("\"trace_id\":\"{trace_id}\",\"span_id\":\"{span_id}\","));
        }
        writer.write_str(&line)
    }
}

/// The OpenTelemetry trace and span IDs for the span an event belongs
/// to, if any.
///
/// This reads the ambient OpenTelemetry context — `Context::current()`
/// — rather than asking the tracing dispatcher for the current span.
/// That distinction matters: the dispatcher is unavailable inside a
/// layer callback. Event dispatch runs inside a `get_default` closure,
/// which holds the dispatcher's reentrancy guard, so any nested
/// `get_default` — and therefore `Span::current()`,
/// `dispatch.current_span()`, and `get_otel_context` — returns an empty
/// dispatcher while an event is being formatted (verified
/// empirically: all three come back empty inside `format_event`,
/// while they work from ordinary code). The ambient context, by
/// contrast, is attached to the thread by the OpenTelemetry layer's
/// `on_enter` (its default `context_activation` is on) and detached
/// on exit, so it is exactly the entered span's context while an
/// event inside that span is formatted — with no dispatcher involved
/// and no private `tracing-opentelemetry` types needed.
///
/// With the `traces` feature off there is no `OpenTelemetryLayer`, so
/// there is never a context to report. The IDs are the 32- and 16-digit
/// lowercase hex of the trace and span IDs.
fn current_span_context() -> Option<(String, String)> {
    #[cfg(feature = "traces")]
    {
        use opentelemetry::trace::TraceContextExt as _;
        let span_context = opentelemetry::Context::current().span().span_context().clone();
        if span_context.is_valid() {
            return Some((span_context.trace_id().to_string(), span_context.span_id().to_string()));
        }
    }
    None
}

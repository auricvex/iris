//! Log provider construction.
//!
//! Turns the log section of [`Config`](crate::config::Config) into an
//! SDK logger provider, using the OTLP log exporter built by the transport
//! module, behind the SDK batch processor configured from the resolved
//! batch settings. The `OpenTelemetryTracingBridge` that forwards
//! `tracing` events into the provider is wired up by the crate facade,
//! not here.

use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::{BatchConfigBuilder, BatchLogProcessor, SdkLoggerProvider};

use crate::config::Config;
use crate::config::batch::BatchSettings;
use crate::error::{Error, Result};

/// Translate spectro batch settings into an SDK log batch config, starting
/// from the SDK defaults (which already reflect the `OTEL_BLRP_*`
/// environment variables — spectro validates those first, in
/// [`ConfigBuilder::build`](crate::config::ConfigBuilder::build)) and
/// overriding only the settings that were set.
///
/// There is no export-timeout knob here: SDK 0.33 only exposes a log
/// export timeout behind the experimental async log-processor feature,
/// so the field is never set for logs.
fn batch_config(settings: &BatchSettings) -> opentelemetry_sdk::logs::BatchConfig {
    let mut builder = BatchConfigBuilder::default();
    if let Some(delay) = settings.schedule_delay {
        builder = builder.with_scheduled_delay(delay);
    }
    if let Some(size) = settings.max_queue_size {
        builder = builder.with_max_queue_size(size);
    }
    if let Some(size) = settings.max_export_batch_size {
        builder = builder.with_max_export_batch_size(size);
    }
    builder.build()
}

/// Build the SDK logger provider for the given configuration.
///
/// The provider uses the OTLP log exporter for the configured exporter,
/// behind the SDK batch processor.
///
/// Fails with [`Error::InvalidConfig`] when logs or the exporter are not
/// configured, or when no transport feature is enabled to export with.
/// The transport check is a backstop: the facade also fails fast in that
/// configuration, so direct callers of this function see the same error.
pub(crate) fn build_logger_provider(
    config: &Config,
    resource: &Resource,
) -> Result<SdkLoggerProvider> {
    let Some(logs) = config.logs.as_ref() else {
        return Err(Error::invalid_config("logs", "logs are not configured"));
    };
    let Some(exporter) = logs.exporter.as_ref().or(config.exporter.as_ref()) else {
        return Err(Error::invalid_config("exporter", "no exporter configured"));
    };
    // Without a transport feature there is no exporter to build, so the
    // provider cannot be constructed. This block must stay cfg-gated along
    // with the construction below: the `log_exporter` binding only exists
    // when a transport feature is enabled.
    #[cfg(not(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json")))]
    {
        let _ = (logs, exporter);
        return Err(Error::invalid_config(
            "exporter",
            "OTLP export requires a transport feature (otlp-http, otlp-grpc, or otlp-json)",
        ));
    }
    #[cfg(any(feature = "otlp-http", feature = "otlp-grpc", feature = "otlp-json"))]
    {
        let log_exporter = crate::transport::build_log_exporter(exporter)?;
        let processor = BatchLogProcessor::builder(log_exporter)
            .with_batch_config(batch_config(&logs.batch))
            .build();
        Ok(SdkLoggerProvider::builder()
            .with_resource(resource.clone())
            .with_log_processor(processor)
            .build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Exporter;

    #[test]
    #[cfg(all(feature = "otlp-http", feature = "logs"))]
    fn logger_provider_builds_with_custom_batch_settings() {
        let config = Config::builder()
            .service_name("test-svc")
            .exporter(Exporter::builder().endpoint("http://localhost:4318").build())
            .logs(
                crate::config::LogsConfig::builder()
                    .batch_schedule_delay(std::time::Duration::from_millis(500))
                    .batch_max_queue_size(512)
                    .build(),
            )
            .build()
            .unwrap();
        let resource = Resource::builder().with_service_name("test-svc").build();
        let _provider = build_logger_provider(&config, &resource)
            .expect("a provider with custom batch settings must build");
    }

    #[test]
    fn batch_config_defaults_match_the_spec() {
        // With nothing set, the SDK defaults apply: 1s delay, 2048 queue,
        // 512 batch. There is no export-timeout field to pin: in the
        // thread-based build the SDK struct has no such field at all (it
        // exists only behind the experimental async log-processor
        // feature), even though the spec default is 30s. `BatchConfig`
        // fields are private, so assert through the debug rendering,
        // qualified by field name so one value cannot match another.
        let debug = format!("{:?}", batch_config(&BatchSettings::default()));
        assert!(debug.contains("scheduled_delay: 1s"), "{debug}");
        assert!(debug.contains("max_queue_size: 2048"), "{debug}");
        assert!(debug.contains("max_export_batch_size: 512"), "{debug}");
    }

    #[test]
    fn batch_config_applies_set_fields() {
        let settings = BatchSettings {
            schedule_delay: Some(std::time::Duration::from_millis(500)),
            max_queue_size: Some(512),
            max_export_batch_size: Some(128),
            ..Default::default()
        };
        let debug = format!("{:?}", batch_config(&settings));
        assert!(debug.contains("scheduled_delay: 500ms"), "{debug}");
        assert!(debug.contains("max_queue_size: 512"), "{debug}");
        assert!(debug.contains("max_export_batch_size: 128"), "{debug}");
    }

    /// JSON console lines carry the current span's `trace_id`/`span_id`.
    ///
    /// Lives here rather than in `init`'s tests: `init.rs` is at its
    /// 350-line cap, and this is the console log formatter's behaviour.
    /// The formatter itself lives in `crate::init` and is built through
    /// the same `fmt::layer().json().event_format(...)` call
    /// `base_layers` uses, writing to a buffer instead of stdout.
    #[test]
    #[cfg(feature = "traces")]
    fn json_lines_carry_trace_and_span_ids_inside_a_span() {
        use std::sync::{Arc, Mutex};

        use opentelemetry::trace::TracerProvider as _;
        use opentelemetry_sdk::trace::SdkTracerProvider;
        use tracing_opentelemetry::OpenTelemetryLayer;
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::{fmt, registry};

        use crate::init::JsonWithTraceIds;

        /// `io::Write` into a shared buffer, for capturing fmt output.
        struct SharedWriter(Arc<Mutex<Vec<u8>>>);

        impl std::io::Write for SharedWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        // Read the value of a top-level string field from one JSON log line.
        let field: for<'a> fn(&'a str, &str, usize) -> &'a str = |line, key, len| {
            let start = line.find(&format!("\"{key}\":\"")).expect("key present") + key.len() + 4;
            &line[start..start + len]
        };

        let buf = Arc::new(Mutex::new(Vec::new()));
        let writer_buf = buf.clone();
        let provider = SdkTracerProvider::builder().build();
        // The fmt layer goes on first: `JsonWithTraceIds` implements
        // `FormatEvent` concretely over `Registry`, so it can only layer
        // directly on the registry; the OTel layer is generic over the
        // subscriber and goes on second. Layer order does not affect
        // what this test asserts (JSON content and span IDs).
        let subscriber = registry()
            .with(
                fmt::layer()
                    .json()
                    .event_format(JsonWithTraceIds { inner: fmt::format::json() })
                    .with_writer(move || SharedWriter(writer_buf.clone())),
            )
            .with(OpenTelemetryLayer::new(provider.tracer("test")));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info_span!("work").in_scope(|| tracing::info!("inside span"));
            tracing::info!("outside span");
        });

        let text = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        let mut lines = text.lines().filter(|line| !line.is_empty());
        let inside = lines.next().expect("first line");
        let outside = lines.next().expect("second line");
        assert!(lines.next().is_none(), "exactly two lines: {text}");

        // trace_id is 32 lowercase hex digits, span_id 16; both non-zero.
        let trace_id = field(inside, "trace_id", 32);
        let span_id = field(inside, "span_id", 16);
        assert!(trace_id.chars().all(|c| c.is_ascii_hexdigit()), "trace_id: {trace_id}");
        assert!(span_id.chars().all(|c| c.is_ascii_hexdigit()), "span_id: {span_id}");
        assert!(trace_id != "00000000000000000000000000000000" && span_id != "0000000000000000");
        assert!(
            !outside.contains("trace_id") && !outside.contains("span_id"),
            "no span, no ids: {outside}"
        );
    }
}

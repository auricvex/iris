//! Lifecycle guard: [`Guard`], returned by initialization and held for
//! the life of the process. Dropping it flushes best-effort; explicit
//! [`Guard::shutdown`] is the reporting path.

use std::fmt::{Debug, Formatter};
#[cfg(all(feature = "metrics", feature = "prometheus"))]
use std::net::SocketAddr;
use std::time::Duration;

use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;

use crate::error::{Error, Result};
#[cfg(feature = "metrics")]
use crate::metrics::Metrics;
#[cfg(all(feature = "metrics", feature = "prometheus"))]
use crate::prometheus::Listener;

/// Guard managing the lifecycle of the observability stack.
///
/// Keep alive for the duration of your application. Dropping the guard
/// triggers a best-effort synchronous flush; for error reporting, call
/// [`Guard::shutdown`] explicitly. After [`Guard::shutdown`] (or
/// [`Guard::shutdown_async`]) returns, calling it again is a no-op that
/// returns `Ok(())`.
pub struct Guard {
    pub(crate) trace_provider: Option<SdkTracerProvider>,
    pub(crate) log_provider: Option<SdkLoggerProvider>,
    #[cfg(feature = "metrics")]
    pub(crate) metrics: Option<Metrics>,
    // M13: the standalone Prometheus listener started by `init()`;
    // `None` when the metrics exporter is not Prometheus or the
    // listener is disabled in [`crate::config::PrometheusConfig`].
    #[cfg(all(feature = "metrics", feature = "prometheus"))]
    pub(crate) prometheus_listener: Option<Listener>,
    // M12: the rolling file writer, if one was configured.
    pub(crate) file_appender: Option<crate::file_appender::FileAppender>,
    // MS5: per-signal shutdown bounds, resolved at init from the
    // configured exporter timeouts (see `crate::init::shutdown_timeout`
    // via `init_with_config`): the trace exporter's timeout, else the
    // global exporter's, else the SDK's 5 s default. `shutdown()` passes
    // these to the providers' `shutdown_with_timeout`, so a shutdown
    // waits at most this long per provider instead of the SDK default.
    // Metrics has no equivalent field: the SDK's periodic reader ignores
    // the timeout argument, so its shutdown stays on the SDK's internal
    // 5 s bound (see [`Guard::shutdown`]).
    pub(crate) trace_shutdown_timeout: Duration,
    // Bound for shutting down the log provider, resolved the same way
    // as `trace_shutdown_timeout`.
    pub(crate) log_shutdown_timeout: Duration,
    pub(crate) service_name: String,
}

impl Debug for Guard {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("Guard");
        debug.field("service_name", &self.service_name);
        debug.field("traces", &self.trace_provider.is_some());
        debug.field("logs", &self.log_provider.is_some());
        #[cfg(feature = "metrics")]
        debug.field("metrics", &self.metrics.is_some());
        // M13: whether a Prometheus listener is held.
        #[cfg(all(feature = "metrics", feature = "prometheus"))]
        debug.field("prometheus_listener", &self.prometheus_listener.is_some());
        // M12: whether a file writer is held.
        debug.field("file_appender", &self.file_appender.is_some());
        // MS5: the per-signal shutdown bounds.
        debug.field("trace_shutdown_timeout", &self.trace_shutdown_timeout);
        debug.field("log_shutdown_timeout", &self.log_shutdown_timeout);
        debug.finish_non_exhaustive()
    }
}

impl Guard {
    /// Get the metrics handle, if one was built: metrics enabled, and
    /// either an OTLP endpoint configured, or the Console or Prometheus
    /// exporter kind (neither needs an endpoint). `None` when metrics
    /// are disabled, or when the metrics exporter is OTLP with no
    /// endpoint set.
    #[cfg(feature = "metrics")]
    #[must_use]
    pub fn metrics(&self) -> Option<&Metrics> {
        self.metrics.as_ref()
    }

    /// Get the address the Prometheus standalone listener is bound to,
    /// if it is running. `None` when the metrics exporter is not
    /// Prometheus or the listener is disabled in
    /// [`crate::config::PrometheusConfig`].
    #[cfg(all(feature = "metrics", feature = "prometheus"))]
    #[must_use]
    pub fn prometheus_addr(&self) -> Option<SocketAddr> {
        self.prometheus_listener.as_ref().map(Listener::local_addr)
    }

    /// Get the service name.
    #[must_use]
    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    /// Flush all pending telemetry without shutting down.
    ///
    /// Flushes the trace, log, and metrics providers, and the file
    /// writer when one is configured. Every provider is flushed even if
    /// an earlier one fails; the first error is returned.
    ///
    /// The flush is bounded by the SDK: the providers expose no
    /// flush-with-timeout API, and each processor's `force_flush` waits
    /// at most its internal 5 s. The configured exporter timeout is
    /// honoured by [`Guard::shutdown`], not here.
    ///
    /// # Errors
    ///
    /// Returns the first flush error, if any.
    pub fn flush(&self) -> Result<()> {
        flush_providers(
            self.trace_provider.as_ref(),
            self.log_provider.as_ref(),
            #[cfg(feature = "metrics")]
            self.metrics.as_ref(),
            self.file_appender.as_ref(),
        )
    }

    /// Gracefully shut down all telemetry providers.
    ///
    /// This is preferred over relying on [`Drop`] because errors can be
    /// reported. Idempotent: a second call is a no-op returning `Ok(())`.
    /// Every provider is shut down even if an earlier one fails; the first
    /// error is returned. Safe to call from a non-tokio thread or from
    /// `spawn_blocking`. Do not call it from a single-threaded tokio
    /// runtime — use [`Guard::shutdown_async`] instead.
    ///
    /// Bounded: the flush is bounded by the SDK's internal 5 s per
    /// processor, and the trace and log providers then shut down with
    /// `shutdown_with_timeout`, using the per-signal exporter timeout
    /// resolved at init (default 10 s, else the SDK's 5 s default when
    /// no exporter is configured for the signal). The metrics provider
    /// takes the same call, but SDK 0.33.1's periodic reader ignores
    /// the timeout argument and shuts down on its internal 5 s bound,
    /// so the metrics shutdown is bounded by the SDK, not by the
    /// configured timeout.
    ///
    /// The flush runs first on purpose: the SDK's
    /// `shutdown_with_timeout` discards the final export's result (it
    /// maps the batch worker's reply to `Ok(())`), so without the flush
    /// a failing final export would be silently swallowed. Flushing
    /// first reports it — `force_flush` returns the export result —
    /// and the first error across both phases is returned.
    ///
    /// No runtime check enforces the single-threaded rule above: tokio
    /// exposes no API that distinguishes a current-thread worker from a
    /// `spawn_blocking` thread (both report the same `Handle` and both
    /// carry a task ID), so a check would falsely reject the documented
    /// `spawn_blocking` pattern. The rule is enforced by documentation
    /// and by the regression test that proves [`Guard::shutdown_async`]
    /// and `spawn_blocking` shutdowns complete from a current-thread
    /// runtime.
    ///
    /// Dropped spans and logs are not reported here: the SDK counts a
    /// full batch queue's drops internally and exposes no count to read
    /// (the total appears only in its shutdown log events), so a
    /// shutdown that dropped records still returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// Returns the first shutdown error, if any.
    pub fn shutdown(&mut self) -> Result<()> {
        // MS5: flush first (see the docs above), so a failing final
        // export is reported instead of swallowed by the SDK shutdown.
        // Every provider is still shut down even when the flush failed;
        // the flush error wins because it happened first.
        let mut first = flush_providers(
            self.trace_provider.as_ref(),
            self.log_provider.as_ref(),
            #[cfg(feature = "metrics")]
            self.metrics.as_ref(),
            self.file_appender.as_ref(),
        )
        .err();
        if let Err(error) = shutdown_providers(
            self.trace_provider.take(),
            self.trace_shutdown_timeout,
            self.log_provider.take(),
            self.log_shutdown_timeout,
        ) {
            if first.is_none() {
                first = Some(error);
            }
        }
        // M13: stop accepting scrapes before shutting down the
        // providers, so no scrape races provider shutdown.
        #[cfg(all(feature = "metrics", feature = "prometheus"))]
        if let Some(listener) = self.prometheus_listener.take() {
            if let Err(error) = listener.stop() {
                if first.is_none() {
                    first = Some(error);
                }
            }
        }
        #[cfg(feature = "metrics")]
        if let Some(metrics) = self.metrics.take() {
            if let Err(error) = metrics.shutdown() {
                if first.is_none() {
                    first = Some(error);
                }
            }
        }
        // M12: flush the file writer last, then drop it, so a second
        // shutdown is a no-op for the file too. `first` is `mut` in both
        // feature configurations for exactly this block.
        if let Some(appender) = self.file_appender.take() {
            if let Err(error) = appender.flush() {
                if first.is_none() {
                    first = Some(Error::shutdown(format!("file appender flush: {error}")));
                }
            }
        }
        match first {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Gracefully shut down all telemetry providers, from async code.
    ///
    /// Moves the blocking shutdown onto `tokio::task::spawn_blocking`, so
    /// the caller's worker thread is never blocked. Same first-error and
    /// idempotency rules as [`Guard::shutdown`].
    ///
    /// # Errors
    ///
    /// Returns the first shutdown error, if any, or an error if the
    /// shutdown task itself fails.
    #[cfg(feature = "tokio")]
    pub async fn shutdown_async(&mut self) -> Result<()> {
        let trace_provider = self.trace_provider.take();
        let trace_shutdown_timeout = self.trace_shutdown_timeout;
        let log_provider = self.log_provider.take();
        let log_shutdown_timeout = self.log_shutdown_timeout;
        #[cfg(feature = "metrics")]
        let metrics = self.metrics.take();
        // M12: the file writer moves into the blocking task with the
        // providers, and is flushed there.
        let file_appender = self.file_appender.take();
        // M13: the Prometheus listener moves in too, and is stopped
        // there before the providers shut down.
        #[cfg(all(feature = "metrics", feature = "prometheus"))]
        let prometheus_listener = self.prometheus_listener.take();
        tokio::task::spawn_blocking(move || {
            // MS5: flush first, on the blocking thread (same reason as
            // `shutdown`: the SDK shutdown swallows the final export's
            // result, so the flush is the reporting path).
            let mut first = flush_providers(
                trace_provider.as_ref(),
                log_provider.as_ref(),
                #[cfg(feature = "metrics")]
                metrics.as_ref(),
                file_appender.as_ref(),
            )
            .err();
            if let Err(error) = shutdown_providers(
                trace_provider,
                trace_shutdown_timeout,
                log_provider,
                log_shutdown_timeout,
            ) {
                if first.is_none() {
                    first = Some(error);
                }
            }
            #[cfg(all(feature = "metrics", feature = "prometheus"))]
            if let Some(listener) = prometheus_listener {
                if let Err(error) = listener.stop() {
                    if first.is_none() {
                        first = Some(error);
                    }
                }
            }
            #[cfg(feature = "metrics")]
            if let Some(metrics) = metrics {
                if let Err(error) = metrics.shutdown() {
                    if first.is_none() {
                        first = Some(error);
                    }
                }
            }
            if let Some(appender) = file_appender {
                if let Err(error) = appender.flush() {
                    if first.is_none() {
                        first = Some(Error::shutdown(format!("file appender flush: {error}")));
                    }
                }
            }
            match first {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
        .await
        .map_err(|error| Error::shutdown(format!("shutdown task failed: {error}")))?
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Best-effort flush only; errors are swallowed and never panic.
        // Explicit shutdown() is the reporting path.
        let _ = self.flush();
    }
}

/// Flush the trace, log, and metrics providers and the file writer,
/// returning the first error. Every provider is flushed even if an
/// earlier one fails.
///
/// This is the shared body of [`Guard::flush`] and the flush-first
/// phase of [`Guard::shutdown`]/[`Guard::shutdown_async`]: the SDK's
/// `shutdown_with_timeout` discards the final export's result, so the
/// flush is the only path that reports a failing export.
fn flush_providers(
    trace_provider: Option<&SdkTracerProvider>,
    log_provider: Option<&SdkLoggerProvider>,
    #[cfg(feature = "metrics")] metrics: Option<&Metrics>,
    file_appender: Option<&crate::file_appender::FileAppender>,
) -> Result<()> {
    let mut first: Option<Error> = None;
    if let Some(provider) = trace_provider {
        if let Err(error) = provider.force_flush() {
            first = Some(Error::shutdown(format!("trace flush: {error}")));
        }
    }
    if let Some(provider) = log_provider {
        if let Err(error) = provider.force_flush() {
            if first.is_none() {
                first = Some(Error::shutdown(format!("log flush: {error}")));
            }
        }
    }
    #[cfg(feature = "metrics")]
    if let Some(metrics) = metrics {
        if let Err(error) = metrics.flush() {
            if first.is_none() {
                first = Some(error);
            }
        }
    }
    // M12: the file writer flushes with everything else.
    if let Some(appender) = file_appender {
        if let Err(error) = appender.flush() {
            if first.is_none() {
                first = Some(Error::shutdown(format!("file appender flush: {error}")));
            }
        }
    }
    match first {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Shut down the trace and log providers, returning the first error.
///
/// Each provider shuts down with `shutdown_with_timeout` and its own
/// bound (see [`Guard::shutdown`]), so a shutdown waits at most the
/// configured exporter timeout per provider.
fn shutdown_providers(
    trace_provider: Option<SdkTracerProvider>,
    trace_timeout: Duration,
    log_provider: Option<SdkLoggerProvider>,
    log_timeout: Duration,
) -> Result<()> {
    let mut first: Option<Error> = None;
    if let Some(provider) = trace_provider {
        if let Err(error) = provider.shutdown_with_timeout(trace_timeout) {
            first = Some(Error::shutdown(format!("trace shutdown: {error}")));
        }
    }
    if let Some(provider) = log_provider {
        if let Err(error) = provider.shutdown_with_timeout(log_timeout) {
            if first.is_none() {
                first = Some(Error::shutdown(format!("log shutdown: {error}")));
            }
        }
    }
    match first {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use opentelemetry_sdk::trace::SdkTracerProvider;

    use super::*;

    /// A guard with real trace and log providers and nothing else, for
    /// lifecycle tests that do not need a full `init()`.
    fn test_guard() -> Guard {
        Guard {
            trace_provider: Some(SdkTracerProvider::builder().build()),
            log_provider: Some(SdkLoggerProvider::builder().build()),
            #[cfg(feature = "metrics")]
            metrics: None,
            #[cfg(all(feature = "metrics", feature = "prometheus"))]
            prometheus_listener: None,
            file_appender: None,
            trace_shutdown_timeout: Duration::from_secs(5),
            log_shutdown_timeout: Duration::from_secs(5),
            service_name: "test-svc".to_string(),
        }
    }

    #[test]
    fn shutdown_is_idempotent() {
        let mut guard = test_guard();
        guard.shutdown().expect("first shutdown succeeds");
        guard.shutdown().expect("second shutdown is a no-op");
        // Dropping after shutdown flushes nothing and never panics.
    }

    #[test]
    fn drop_without_shutdown_is_best_effort() {
        drop(test_guard());
    }
}

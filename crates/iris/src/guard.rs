//! Lifecycle guard: [`Guard`], returned by initialization and held for
//! the life of the process. Dropping it flushes best-effort; explicit
//! [`Guard::shutdown`] is the reporting path.

use std::fmt::{Debug, Formatter};
#[cfg(all(feature = "metrics", feature = "prometheus"))]
use std::net::SocketAddr;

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
        debug.finish_non_exhaustive()
    }
}

impl Guard {
    /// Get the metrics handle, if metrics are enabled and an endpoint is
    /// configured.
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
    /// # Errors
    ///
    /// Returns the first flush error, if any.
    pub fn flush(&self) -> Result<()> {
        let mut first: Option<Error> = None;
        if let Some(provider) = &self.trace_provider {
            if let Err(error) = provider.force_flush() {
                first = Some(Error::shutdown(format!("trace flush: {error}")));
            }
        }
        if let Some(provider) = &self.log_provider {
            if let Err(error) = provider.force_flush() {
                if first.is_none() {
                    first = Some(Error::shutdown(format!("log flush: {error}")));
                }
            }
        }
        #[cfg(feature = "metrics")]
        if let Some(metrics) = &self.metrics {
            if let Err(error) = metrics.flush() {
                if first.is_none() {
                    first = Some(error);
                }
            }
        }
        // M12: the file writer flushes with everything else.
        if let Some(appender) = &self.file_appender {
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

    /// Gracefully shut down all telemetry providers.
    ///
    /// This is preferred over relying on [`Drop`] because errors can be
    /// reported. Idempotent: a second call is a no-op returning `Ok(())`.
    /// Every provider is shut down even if an earlier one fails; the first
    /// error is returned. Safe to call from a non-tokio thread or from
    /// `spawn_blocking`. Do not call it from a single-threaded tokio
    /// runtime — use [`Guard::shutdown_async`] instead.
    ///
    /// # Errors
    ///
    /// Returns the first shutdown error, if any.
    pub fn shutdown(&mut self) -> Result<()> {
        #[cfg(feature = "metrics")]
        let mut first =
            shutdown_providers(self.trace_provider.take(), self.log_provider.take()).err();
        #[cfg(not(feature = "metrics"))]
        let mut first =
            shutdown_providers(self.trace_provider.take(), self.log_provider.take()).err();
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
        let log_provider = self.log_provider.take();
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
            #[cfg(feature = "metrics")]
            let mut first = shutdown_providers(trace_provider, log_provider).err();
            #[cfg(not(feature = "metrics"))]
            let mut first = shutdown_providers(trace_provider, log_provider).err();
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

/// Shut down the trace and log providers, returning the first error.
fn shutdown_providers(
    trace_provider: Option<SdkTracerProvider>,
    log_provider: Option<SdkLoggerProvider>,
) -> Result<()> {
    let mut first: Option<Error> = None;
    if let Some(provider) = trace_provider {
        if let Err(error) = provider.shutdown() {
            first = Some(Error::shutdown(format!("trace shutdown: {error}")));
        }
    }
    if let Some(provider) = log_provider {
        if let Err(error) = provider.shutdown() {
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

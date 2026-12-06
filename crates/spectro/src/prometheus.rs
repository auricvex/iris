//! Prometheus scrape endpoint: rendering, mountable handler, listener.
//!
//! When the metrics exporter is Prometheus, the meter provider is built
//! with an `opentelemetry-prometheus` exporter as its reader. That
//! exporter wraps a `ManualReader` internally: every scrape pulls the
//! current measurements out of the provider pipeline, through that
//! reader, into a `prometheus::Registry`, and the handler renders the
//! registry. Views and the cardinality limit configured on
//! [`crate::config::MetricsConfig`] apply here exactly as they do to
//! OTLP export, because both readers sit behind the same
//! provider builder; the Prometheus reader is just a second reader on it.
//!
//! # Rendering: `OpenMetrics`
//!
//! The `prometheus` crate (0.14) and `opentelemetry-prometheus` (0.33)
//! ship no `OpenMetrics` encoder — only the Prometheus text encoder and
//! a protobuf encoder — so rendering is the text encoder's output plus
//! the `# EOF` terminator the `OpenMetrics` format requires. That is the
//! whole difference for what spectro exports: no timestamps and no
//! exemplars are emitted (see below), and everything else — `# HELP` /
//! `# TYPE` lines, `_total` counter suffixes, `le` histogram buckets —
//! is identical between the two formats. The response content type is
//! `application/openmetrics-text; version=1.0.0; charset=utf-8`.
//!
//! # Exemplars
//!
//! SDK 0.33 never attaches exemplars: there is no exemplar-filter API
//! and every internal aggregator hardcodes an empty exemplar list (see
//! the `# Exemplars` section in [`crate::metrics`]). The rendered
//! output therefore never carries exemplar annotations (`#
//! {trace_id="..."}`); when the SDK gains a filter, exemplars will
//! appear here with no spectro change, because the encoder renders
//! whatever the registry holds.
//!
//! # Handler
//!
//! [`Scraper::scrape`] is framework-agnostic: it returns a
//! [`ScrapeResponse`] carrying the content type and the rendered body,
//! and the caller writes it out however their server works. Mount it
//! on any path; the standalone [`Listener`] serves it on the configured
//! path (default `/metrics`).
//!
//! # Example
//!
//! ```rust
//! use spectro::{Config, ExporterKind, MetricsConfig, PrometheusConfig};
//!
//! let mut guard = Config::builder()
//!     .service_name("doc-example")
//!     .metrics(
//!         MetricsConfig::builder().exporter_kind(ExporterKind::Prometheus).build(),
//!     )
//!     .prometheus(PrometheusConfig::builder().listener_enabled(false).build())
//!     .init()?;
//! // The Prometheus kind always builds a handle with a scraper, so
//! // both are `Some` here; in general, handle the `None` case.
//! if let Some(metrics) = guard.metrics() {
//!     metrics.counter("requests_total").add(1, &[]);
//!     if let Some(scraper) = metrics.scraper() {
//!         let response = scraper.scrape()?;
//!         assert_eq!(response.content_type, spectro::Scraper::CONTENT_TYPE);
//!         assert!(response.body.contains("requests_total"));
//!         assert!(response.body.trim_end().ends_with("# EOF"));
//!     }
//! }
//!
//! guard.shutdown()?;
//! # Ok::<(), spectro::Error>(())
//! ```

#[cfg(test)]
mod tests;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use opentelemetry_prometheus::PrometheusExporter;
use prometheus::{Registry, TextEncoder};

use crate::config::prometheus::PrometheusConfig;
use crate::error::{Error, Result};

/// Renders the current metrics as `OpenMetrics` text.
///
/// Bound to the `prometheus::Registry` the Prometheus exporter writes
/// into; every [`Scraper::scrape`] gathers the registry, which pulls
/// fresh measurements from the meter provider. Cheap to clone (the
/// registry is reference-counted) and safe to share across threads:
/// concurrent scrapes serialize inside the registry and the exporter's
/// collector.
#[derive(Debug, Clone)]
pub struct Scraper {
    registry: Registry,
}

impl Scraper {
    /// Content type of a scrape response: `OpenMetrics` text.
    pub const CONTENT_TYPE: &'static str =
        "application/openmetrics-text; version=1.0.0; charset=utf-8";

    /// Render the current metrics as an `OpenMetrics` response.
    ///
    /// The body ends with the `# EOF` terminator the `OpenMetrics`
    /// format requires. No exemplars are present: SDK 0.33 never
    /// attaches them (see the module docs).
    ///
    /// # Errors
    ///
    /// Returns [`Error::ExporterBuild`] when the registry cannot be
    /// encoded.
    ///
    /// # Example
    ///
    /// See the module-level example: build a config with the
    /// Prometheus exporter, record a measurement, then render it with
    /// `metrics.scraper()` followed by `scrape()` (both are `Some`
    /// when the metrics exporter is Prometheus).
    pub fn scrape(&self) -> Result<ScrapeResponse> {
        let families = self.registry.gather();
        let mut body = TextEncoder::new()
            .encode_to_string(&families)
            .map_err(|error| Error::exporter_build(error.to_string()))?;
        body.push_str("# EOF\n");
        Ok(ScrapeResponse { content_type: Self::CONTENT_TYPE, body })
    }
}

/// One rendered scrape: content type plus body.
///
/// Returned by [`Scraper::scrape`]; write it out as the HTTP response
/// body, with `content_type` as the `Content-Type` header. The
/// standalone [`Listener`] does exactly that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrapeResponse {
    /// `Content-Type` for the response (see [`Scraper::CONTENT_TYPE`]).
    pub content_type: &'static str,
    /// `OpenMetrics` text, ending with the `# EOF` terminator.
    pub body: String,
}

/// Build the Prometheus exporter (the meter provider's reader) and the
/// [`Scraper`] bound to its registry. The exporter registers its
/// collector into the registry, so gathering the registry pulls fresh
/// measurements from the provider pipeline.
pub(crate) fn build_exporter() -> Result<(PrometheusExporter, Scraper)> {
    let registry = Registry::new();
    let exporter = opentelemetry_prometheus::exporter()
        .with_registry(registry.clone())
        .build()
        .map_err(|error| Error::exporter_build(error.to_string()))?;
    Ok((exporter, Scraper { registry }))
}

/// Standalone Prometheus scrape listener.
///
/// Serves the [`Scraper`] on one path (default `/metrics`, see
/// [`PrometheusConfig`]) over plain HTTP, on a `std::thread` per
/// listener — no HTTP-server dependency: the request shape is one
/// `GET` line plus headers, and the response is one write. The accept
/// loop polls with a 5 ms sleep so shutdown is prompt; connections are
/// handled inline in the loop with a 5 s read timeout, so a client
/// that connects and sends nothing cannot stall scrapes, and a slow
/// scrape delays the next accept only by the scrape itself.
///
/// Start it with [`Listener::start`]; stop it with
/// [`Listener::stop`], which joins the accept thread. Dropping it
/// without stopping only signals shutdown — the thread is detached,
/// exits on its own within one poll interval, and never blocks process
/// exit. [`Guard`](crate::Guard) owns the listener started by
/// `init()` and stops it first in shutdown, before the providers.
#[derive(Debug)]
pub struct Listener {
    handle: Option<thread::JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
    local_addr: std::net::SocketAddr,
}

impl Listener {
    /// Start serving the scraper on the configured address and path.
    ///
    /// Binds immediately, so a port already in use fails here — before
    /// the tracing subscriber is installed when called from `init()`.
    /// The bound address (with an ephemeral port, when the configured
    /// port is `0`) is available from [`Listener::local_addr`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Initialization`] when the address cannot be
    /// bound or the accept thread cannot be started.
    ///
    /// # Example
    ///
    /// ```rust
    /// use std::io::{Read, Write};
    /// use std::net::TcpStream;
    /// use std::time::Duration;
    ///
    /// use spectro::{Config, ExporterKind, MetricsConfig, PrometheusConfig};
    ///
    /// let mut guard = Config::builder()
    ///     .service_name("doc-example")
    ///     .metrics(
    ///         MetricsConfig::builder().exporter_kind(ExporterKind::Prometheus).build(),
    ///     )
    ///     .prometheus(
    ///         PrometheusConfig::builder()
    ///             .listen_addr(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
    ///             .build(),
    ///     )
    ///     .init()?;
    /// let Some(addr) = guard.prometheus_addr() else {
    ///     // Unreachable in this example: the listener is running when
    ///     // the metrics exporter is Prometheus and the listener is
    ///     // enabled, so there is always an address to connect to.
    ///     guard.shutdown()?;
    ///     return Ok(());
    /// };
    /// let mut stream = TcpStream::connect(addr)?;
    /// stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    /// stream.write_all(b"GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n")?;
    /// let mut response = String::new();
    /// stream.read_to_string(&mut response)?;
    /// assert!(response.starts_with("HTTP/1.1 200 OK"));
    /// assert!(response.contains("application/openmetrics-text"));
    ///
    /// guard.shutdown()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn start(scraper: &Scraper, config: &PrometheusConfig) -> Result<Self> {
        let listener = TcpListener::bind(config.listen_addr).map_err(|error| {
            Error::initialization(format!(
                "prometheus listener bind on {} failed: {error}",
                config.listen_addr
            ))
        })?;
        let local_addr = listener.local_addr().map_err(|error| {
            Error::initialization(format!("prometheus listener local address failed: {error}"))
        })?;
        listener.set_nonblocking(true).map_err(|error| {
            Error::initialization(format!("prometheus listener setup failed: {error}"))
        })?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let thread_scraper = scraper.clone();
        let path = config.path.clone();
        let handle = thread::Builder::new()
            .name("spectro-prometheus-listener".to_string())
            .spawn(move || serve(&listener, &thread_scraper, &path, &thread_shutdown))
            .map_err(|error| {
                Error::initialization(format!("prometheus listener thread failed: {error}"))
            })?;
        Ok(Self { handle: Some(handle), shutdown, local_addr })
    }

    /// The address the listener is bound to (the real port when the
    /// configured port was `0`).
    #[must_use]
    pub fn local_addr(&self) -> std::net::SocketAddr {
        self.local_addr
    }

    /// Stop the listener: signal the accept loop and join its thread.
    ///
    /// Idempotent in effect — `stop` consumes the listener, so it can
    /// only run once; dropping the listener instead only signals
    /// shutdown without joining. Stopping is fast: the loop polls
    /// every 5 ms, and the only work after the signal is finishing the
    /// connection in hand, if any.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Shutdown`] if the accept thread panicked.
    pub fn stop(mut self) -> Result<()> {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            handle.join().map_err(|_| Error::shutdown("prometheus listener thread panicked"))?;
        }
        Ok(())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Signal only: joining here could block a `Drop` that runs on
        // an arbitrary thread, and the detached thread exits on its own
        // within one poll interval anyway.
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

/// Accept loop: poll for connections so the shutdown flag is honoured
/// promptly, handle each connection inline. Takes references: the
/// spawned thread owns the listener, scraper, path, and flag, and lends
/// them to the loop for its lifetime.
fn serve(listener: &TcpListener, scraper: &Scraper, path: &str, shutdown: &Arc<AtomicBool>) {
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => handle_connection(stream, scraper, path),
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// One HTTP exchange: read the request, route it, write one response.
fn handle_connection(mut stream: TcpStream, scraper: &Scraper, path: &str) {
    // Accepted sockets inherit the listener's non-blocking mode; the
    // exchange below needs blocking reads, and the read timeout bounds
    // a client that connects and sends nothing.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(read_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read_half);
    let (status, content_type, body) = respond(&mut reader, scraper, path);
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Route one request: `GET <path>` scrapes, anything else is an error.
///
/// The query string is ignored (`/metrics?x=1` still scrapes).
/// Headers are drained (bounded at 64 lines) so the reader is positioned
/// for the next read; bodies are never read — scrapes have none.
fn respond(
    reader: &mut BufReader<TcpStream>,
    scraper: &Scraper,
    path: &str,
) -> (&'static str, &'static str, String) {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
        return ("400 Bad Request", "text/plain", "bad request".to_string());
    }
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return ("400 Bad Request", "text/plain", "bad request".to_string());
    };
    let mut lines = 0;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => {
                return ("400 Bad Request", "text/plain", "bad request".to_string());
            }
            Ok(_) => {}
        }
        lines += 1;
        if line == "\r\n" || line == "\n" {
            break;
        }
        if lines > 64 {
            return (
                "431 Request Header Fields Too Large",
                "text/plain",
                "too many headers".to_string(),
            );
        }
    }
    if method != "GET" {
        return ("405 Method Not Allowed", "text/plain", "method not allowed".to_string());
    }
    let request_path = target.split('?').next().unwrap_or(target);
    if request_path != path {
        return ("404 Not Found", "text/plain", "not found".to_string());
    }
    match scraper.scrape() {
        Ok(response) => ("200 OK", response.content_type, response.body),
        Err(error) => ("500 Internal Server Error", "text/plain", error.to_string()),
    }
}

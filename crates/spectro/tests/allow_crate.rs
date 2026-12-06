//! `allow_crate` filters console and file output (Option A,
//! docs/allow-crate-option.md): a blocked crate's events never reach the
//! file, an allowed crate's do, spectro's own startup line stays visible
//! by default, and a span from a blocked crate still exports to OTLP —
//! sampling, not the log filter, decides traces.
//!
//! One test only: the global subscriber can only be initialized once per
//! process, and each test file is its own process.

#![cfg(all(feature = "traces", feature = "otlp-http"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use std::{fs, thread};

use spectro::config::Rotation;
use spectro::{Config, Exporter, FileAppenderConfig, TracingConfig};

/// Counts of POSTs per OTLP signal path.
#[derive(Default)]
struct Counts {
    traces: AtomicUsize,
    logs: AtomicUsize,
    metrics: AtomicUsize,
}

/// Accept connections forever, handing each to a thread that answers 200.
#[allow(clippy::needless_pass_by_value)]
fn serve(listener: TcpListener, counts: Arc<Counts>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let counts = Arc::clone(&counts);
                thread::spawn(move || handle(stream, counts));
            }
            Err(_) => return,
        }
    }
}

/// Read one HTTP request, count it by path, answer 200.
#[allow(clippy::needless_pass_by_value)]
fn handle(stream: TcpStream, counts: Arc<Counts>) {
    let mut reader = BufReader::new(stream);
    let mut content_length = 0usize;
    let mut path = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if path.is_empty() && line.starts_with("POST ") {
                    path = line.trim().to_string();
                }
                if let Some(value) = line.strip_prefix("Content-Length:") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    match path.as_str() {
        "POST /v1/traces HTTP/1.1" => {
            counts.traces.fetch_add(1, Ordering::SeqCst);
        }
        "POST /v1/logs HTTP/1.1" => {
            counts.logs.fetch_add(1, Ordering::SeqCst);
        }
        "POST /v1/metrics HTTP/1.1" => {
            counts.metrics.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
    let _ = reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let _ = reader.get_mut().flush();
}

/// Unique temp directory, so tests can run in parallel.
static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir() -> std::io::Result<PathBuf> {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("spectro-allow-crate-{n}-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn allow_crate_filters_file_output_but_not_span_export() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake collector");
    let port = listener.local_addr().expect("local addr").port();
    let counts = Arc::new(Counts::default());
    let server_counts = Arc::clone(&counts);
    thread::spawn(move || serve(listener, server_counts));

    let dir = temp_dir().expect("temp dir is created");
    let file_config = FileAppenderConfig::builder()
        .directory(&dir)
        .prefix("allow-crate")
        .rotation(Rotation::Daily)
        .keep_files(7)
        .build();

    #[allow(unused_mut)]
    let mut config = Config::builder()
        .service_name("allow-crate-test")
        .allow_crate("my_service")
        .file_appender(file_config)
        .tracing(
            TracingConfig::builder()
                .exporter(Exporter::builder().endpoint(format!("http://127.0.0.1:{port}")).build())
                .build(),
        );
    #[cfg(not(feature = "logs"))]
    let config = config.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let config = config.disable_metrics();
    let mut guard = config.init().expect("init succeeds");

    // A span from a crate that is NOT allowed: it must still export —
    // sampling decides traces, the log filter never gates spans. Its
    // event, though, must not reach the file.
    tracing::info_span!(target: "blocked_crate", "blocked span").in_scope(|| {
        tracing::info!(target: "blocked_crate", "blocked event");
    });
    tracing::info!(target: "my_service", "allowed event");

    guard.flush().expect("flush succeeds");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while counts.traces.load(Ordering::SeqCst) < 1 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    // Give the other signals a chance to (incorrectly) export, then assert.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(counts.traces.load(Ordering::SeqCst), 1, "span from a blocked crate still exports");
    assert_eq!(counts.logs.load(Ordering::SeqCst), 0, "logs have no endpoint and must not export");

    guard.shutdown().expect("shutdown succeeds");

    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("log dir is readable")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("allow-crate."))
        .collect();
    names.sort();
    assert_eq!(names.len(), 1, "one daily file: {names:?}");
    let text = fs::read_to_string(dir.join(&names[0])).expect("daily file is readable");
    assert!(text.contains("allowed event"), "allowed crate reaches the file: {text}");
    assert!(
        text.contains("Observability initialized"),
        "spectro startup line stays visible by default: {text}"
    );
    assert!(!text.contains("blocked event"), "blocked crate event must not reach the file: {text}");
    assert!(!text.contains("blocked_crate"), "no file line comes from the blocked crate: {text}");

    let _ = fs::remove_dir_all(&dir);
}

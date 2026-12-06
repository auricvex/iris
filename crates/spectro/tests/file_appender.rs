//! Rolling file log appender: end-to-end through `init()`, plus
//! direct `FileAppender` rotation and retention behaviour.
//!
//! One `init()` per file: the global subscriber can only be installed
//! once per process. The direct-appender tests need no subscriber, so
//! they run as separate tests in the same file.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(any(feature = "traces", feature = "logs"))]
use spectro::ExporterKind;
#[cfg(feature = "logs")]
use spectro::LogsConfig;
#[cfg(feature = "traces")]
use spectro::TracingConfig;
use spectro::config::Rotation;
use spectro::{Config, Error, FileAppender, FileAppenderConfig};

/// Unique temp directory per test, so tests can run in parallel.
static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> std::io::Result<PathBuf> {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir()
        .join(format!("spectro-file-appender-{tag}-{n}-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn cleanup(dir: &PathBuf) {
    let _ = fs::remove_dir_all(dir);
}

/// The log files in `dir` whose names start with `prefix`.
fn log_files(dir: &PathBuf, prefix: &str) -> std::io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    Ok(names)
}

#[test]
fn init_writes_json_lines_to_the_rolling_file() {
    let dir = temp_dir("init").expect("temp dir is created");
    let file_config = FileAppenderConfig::builder()
        .directory(&dir)
        .prefix("init-test")
        .rotation(Rotation::Daily)
        .keep_files(7)
        .build();

    // A missing directory fails init before any subscriber is
    // installed, so the good init below can still run in this file.
    let bad = Config::builder()
        .service_name("bad-dir")
        .file_appender(FileAppenderConfig::builder().prefix("bad").build())
        .build()
        .expect("bad-dir config builds");
    assert!(matches!(spectro::init_with_config(bad), Err(Error::InvalidConfig { .. })));

    #[allow(unused_mut)]
    let mut config = Config::builder()
        .service_name("file-appender-test")
        .allow_crate("file_appender")
        .file_appender(file_config);
    #[cfg(feature = "traces")]
    let config =
        config.tracing(TracingConfig::builder().exporter_kind(ExporterKind::Console).build());
    #[cfg(feature = "logs")]
    let config = config.logs(LogsConfig::builder().exporter_kind(ExporterKind::Console).build());
    #[cfg(not(feature = "traces"))]
    let config = config.disable_tracing();
    #[cfg(not(feature = "logs"))]
    let config = config.disable_logging();
    #[cfg(not(feature = "metrics"))]
    let config = config.disable_metrics();
    let mut guard = config.init().expect("init with a file appender succeeds");

    // One event inside a span, one outside: the file's JSON lines
    // carry trace/span IDs only for the first.
    tracing::info_span!("file-test-span").in_scope(|| {
        tracing::info!("hello from inside a span");
    });
    tracing::info!("hello from outside any span");
    guard.flush().expect("flush succeeds");
    guard.shutdown().expect("shutdown succeeds");
    guard.shutdown().expect("second shutdown is a no-op");

    let files = log_files(&dir, "init-test.").expect("log dir is readable");
    assert_eq!(files.len(), 1, "one daily file: {files:?}");
    let text = fs::read_to_string(dir.join(&files[0])).expect("daily file is readable");
    // Only the test crate's own lines are asserted by count, but every
    // line in the file must come from an allowed target: the per-layer
    // filter (Option A, docs/allow-crate-option.md) gates the file layer,
    // so only `file_appender` (allowed here) plus the defaults `spectro`
    // and `opentelemetry_sdk` can appear.
    let own: Vec<&str> =
        text.lines().filter(|line| line.contains("\"target\":\"file_appender\"")).collect();
    assert_eq!(own.len(), 2, "two lines from this test crate: {text}");
    assert!(
        text.lines().all(|line| line.contains("\"target\":\"file_appender\"")
            || line.contains("\"target\":\"spectro")
            || line.contains("\"target\":\"opentelemetry_sdk\"")),
        "every file line comes from an allowed target: {text}"
    );
    let (inside, outside) = (own[0], own[1]);
    assert!(inside.contains("hello from inside a span"), "inside: {inside}");
    assert!(outside.contains("hello from outside any span"), "outside: {outside}");
    // Trace/span IDs come from the ambient OTel context, which only
    // exists when the `traces` feature wires the OTel layer in: without
    // it, the in-span line correctly carries no IDs either.
    #[cfg(feature = "traces")]
    assert!(
        inside.contains("trace_id") && inside.contains("span_id"),
        "inside a span, the line carries both IDs: {inside}"
    );
    #[cfg(not(feature = "traces"))]
    assert!(
        !inside.contains("trace_id") && !inside.contains("span_id"),
        "without the traces feature there is no OTel context: {inside}"
    );
    assert!(
        !outside.contains("trace_id") && !outside.contains("span_id"),
        "outside any span, the line carries neither ID: {outside}"
    );
    cleanup(&dir);
}

#[test]
fn new_rejects_an_empty_directory() {
    let config = FileAppenderConfig::builder().prefix("no-dir").build();
    assert!(matches!(FileAppender::new(&config), Err(Error::InvalidConfig { .. })));
}

#[test]
fn new_creates_missing_directories() {
    let base = temp_dir("nested").expect("temp dir is created");
    let dir = base.join("a").join("b");
    let config = FileAppenderConfig::builder().directory(&dir).prefix("nested").build();
    let appender = FileAppender::new(&config).expect("nested dirs are created");
    drop(appender);
    assert!(dir.is_dir(), "the directory was created");
    cleanup(&base);
}

#[test]
fn daily_rotation_prunes_old_files_to_keep_n() {
    let dir = temp_dir("prune").expect("temp dir is created");
    // Five old daily files; the appender keeps the newest two.
    for day in 1..=5 {
        let name = format!("prune.2026-01-0{day}.log");
        fs::write(dir.join(name), format!("old day {day}\n")).expect("old file is written");
    }
    let config = FileAppenderConfig::builder()
        .directory(&dir)
        .prefix("prune")
        .rotation(Rotation::Daily)
        .keep_files(2)
        .build();
    let mut appender = FileAppender::new(&config).expect("appender opens");
    appender.write_all(b"today\n").expect("write succeeds");
    appender.flush().expect("flush succeeds");
    drop(appender);

    let files = log_files(&dir, "prune.").expect("log dir is readable");
    assert_eq!(files.len(), 2, "today plus the newest old file: {files:?}");
    assert!(
        files.iter().any(|name| name == "prune.2026-01-05.log"),
        "the newest old file is kept: {files:?}"
    );
    assert!(
        files.iter().all(|name| name != "prune.2026-01-01.log"),
        "the oldest file is pruned: {files:?}"
    );
    cleanup(&dir);
}

#[test]
fn never_rotation_writes_a_single_file() {
    let dir = temp_dir("never").expect("temp dir is created");
    let config = FileAppenderConfig::builder()
        .directory(&dir)
        .prefix("single")
        .rotation(Rotation::Never)
        .keep_files(2)
        .build();
    let mut appender = FileAppender::new(&config).expect("appender opens");
    appender.write_all(b"first\n").expect("first write");
    appender.write_all(b"second\n").expect("second write");
    appender.flush().expect("flush succeeds");
    drop(appender);

    let files = log_files(&dir, "single").expect("log dir is readable");
    assert_eq!(files, vec!["single.log".to_string()]);
    let text = fs::read_to_string(dir.join("single.log")).expect("single file is readable");
    assert_eq!(text, "first\nsecond\n");
    cleanup(&dir);
}

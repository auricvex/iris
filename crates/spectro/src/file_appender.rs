//! Rolling file log appender: a `tracing-subscriber` writer that
//! appends JSON log lines to dated files.
//!
//! Use it through the builder ([`FileAppenderConfig`]
//! on [`ConfigBuilder`](crate::config::ConfigBuilder)); `init` installs
//! it as a JSON fmt layer, so the file gets the same events (and the
//! same env-filter) as the console, in JSON lines with `trace_id` and
//! `span_id` when the event is inside a span.
//!
//! # Rotation and retention
//!
//! Rotation is by UTC date: [`Rotation::Daily`]
//! starts a new `<prefix>.YYYY-MM-DD.log` at each UTC midnight, and
//! [`Rotation::Never`] writes one
//! `<prefix>.log` forever. UTC is used so the boundary never moves with
//! the machine's time zone. Size-based rotation is deliberately absent:
//! for local development a daily file plus a keep-N cap already bounds
//! disk use, and a size roll needs numbered-file bookkeeping this
//! appender does not want to own.
//!
//! Retention is keep-N: after opening a new daily file, the oldest
//! dated files beyond the newest `keep_files` (counting the current
//! one) are deleted. `0` keeps everything.
//!
//! # Failure behaviour
//!
//! The appender is synchronous: every write goes straight to the file,
//! with no background thread and no buffer to lose on a crash, so a
//! log line is either in the file or the write returned an error. It
//! never panics and never takes the process down:
//!
//! * Build failures (no directory set, directory cannot be created,
//!   first file cannot be opened) are typed errors at init time.
//! * A failed rotation at runtime keeps writing to the current file
//!   instead of dropping the line, and retries on the next write.
//! * Pruning is best-effort: a failure to list or delete old files is
//!   ignored, never surfaced as a write error.
//! * A poisoned mutex (only possible if a writer panicked mid-write,
//!   which this code never does) is recovered from, so logging keeps
//!   working.
//!
//! Flush the appender with [`FileAppender::flush`]; [`Guard`](crate::guard::Guard)
//! does that on `flush()`, `shutdown()`, and best-effort on drop.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing_subscriber::fmt::MakeWriter;

use crate::config::file::{FileAppenderConfig, Rotation};
use crate::error::{Error, Result};

/// A rolling file writer usable as a `tracing-subscriber` fmt-layer
/// writer.
///
/// Cloning is cheap: all clones share one file handle behind a mutex,
/// so the fmt layer and the [`Guard`](crate::guard::Guard) flush the
/// same file.
#[derive(Debug, Clone)]
pub struct FileAppender {
    inner: Arc<Mutex<Inner>>,
}

/// Mutable appender state, held behind the mutex.
#[derive(Debug)]
struct Inner {
    directory: PathBuf,
    prefix: String,
    rotation: Rotation,
    keep_files: usize,
    current: Option<Current>,
}

/// The open file, plus the UTC date it belongs to (`None` when
/// rotation is off and the file is dateless).
#[derive(Debug)]
struct Current {
    date: Option<Date>,
    file: File,
}

/// A UTC calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    year: i32,
    month: u32,
    day: u32,
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FileAppender {
    /// Open the appender for the given settings.
    ///
    /// Creates the directory if it does not exist, and opens (or
    /// creates) the current log file in append mode, so a restart
    /// continues the same day's file instead of truncating it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] when no directory is set, or
    /// [`Error::Initialization`] when the directory cannot be created
    /// or the first log file cannot be opened.
    pub fn new(config: &FileAppenderConfig) -> Result<Self> {
        if config.directory.as_os_str().is_empty() {
            return Err(Error::invalid_config(
                "file_appender.directory",
                "a directory is required",
            ));
        }
        fs::create_dir_all(&config.directory).map_err(|error| {
            Error::initialization(format!(
                "cannot create log directory {}: {error}",
                config.directory.display()
            ))
        })?;
        let mut inner = Inner {
            directory: config.directory.clone(),
            prefix: config.prefix.clone(),
            rotation: config.rotation,
            keep_files: config.keep_files,
            current: None,
        };
        inner.ensure_current(today_utc()).map_err(|error| {
            Error::initialization(format!(
                "cannot open log file in {}: {error}",
                config.directory.display()
            ))
        })?;
        Ok(Self { inner: Arc::new(Mutex::new(inner)) })
    }

    /// Flush the current file's buffers to disk.
    ///
    /// Called by the guard on shutdown; a no-op when no file is open.
    /// A poisoned mutex is recovered from (see the module docs).
    ///
    /// # Errors
    ///
    /// Returns the underlying I/O error if the flush fails.
    pub fn flush(&self) -> io::Result<()> {
        self.flush_file()
    }

    /// Shared flush body for the inherent [`Self::flush`] and the
    /// [`io::Write`] impl, which cannot call each other by name: the
    /// trait method would resolve to itself and recurse.
    fn flush_file(&self) -> io::Result<()> {
        match self.lock().current.as_mut() {
            Some(current) => current.file.flush(),
            None => Ok(()),
        }
    }

    /// Lock the shared state, recovering from poisoning: this code
    /// never panics while holding the lock, so a poisoned mutex can
    /// only come from a panicking writer elsewhere, and logging must
    /// keep working afterwards.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Inner {
    /// File name for a date: `<prefix>.YYYY-MM-DD.log` for daily
    /// rotation, `<prefix>.log` when rotation is off.
    fn file_name(&self, date: Date) -> PathBuf {
        match self.rotation {
            Rotation::Daily => self.directory.join(format!("{}.{date}.log", self.prefix)),
            Rotation::Never => self.directory.join(format!("{}.log", self.prefix)),
        }
    }

    /// Open the file for `today` if none is open or the day rolled
    /// over, then prune old files. On an open failure the previous
    /// file (if any) stays current, so logging continues on a stale
    /// file instead of dropping lines; the next write retries.
    fn ensure_current(&mut self, today: Date) -> io::Result<()> {
        let wanted = match self.rotation {
            Rotation::Daily => Some(today),
            Rotation::Never => None,
        };
        if self.current.as_ref().is_some_and(|current| current.date == wanted) {
            return Ok(());
        }
        let path = self.file_name(today);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        self.current = Some(Current { date: wanted, file });
        // Pruning is best-effort: never let it fail a write.
        self.prune();
        Ok(())
    }

    /// Delete daily files beyond the newest `keep_files`, counting the
    /// current one. Names sort chronologically because the dates are
    /// zero-padded. Failures to list or delete are ignored.
    fn prune(&self) {
        if self.rotation != Rotation::Daily || self.keep_files == 0 {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.directory) else { return };
        let mut dated: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_daily_file(&self.prefix, name))
            .collect();
        dated.sort();
        if dated.len() <= self.keep_files {
            return;
        }
        let drop = dated.len() - self.keep_files;
        for name in dated.iter().take(drop) {
            let _ = fs::remove_file(self.directory.join(name));
        }
    }

    /// Write one buffer, rotating first if the day changed. When the
    /// rotation fails but a file is already open, the line goes to the
    /// stale file; when no file is open at all, the error is returned.
    fn write_dated(&mut self, buf: &[u8], today: Date) -> io::Result<usize> {
        if let Err(error) = self.ensure_current(today) {
            if self.current.is_none() {
                return Err(error);
            }
        }
        match self.current.as_mut() {
            Some(current) => current.file.write(buf),
            None => Err(io::Error::other("no log file is open")),
        }
    }
}

/// Whether `name` is a daily file for this prefix:
/// `<prefix>.YYYY-MM-DD.log` with a ten-character date.
fn is_daily_file(prefix: &str, name: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('.')) else {
        return false;
    };
    let Some(date) = rest.strip_suffix(".log") else { return false };
    date.len() == 10
        && date.as_bytes().get(4) == Some(&b'-')
        && date.as_bytes().get(7) == Some(&b'-')
        && date
            .bytes()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

impl Write for FileAppender {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().write_dated(buf, today_utc())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_file()
    }
}

impl MakeWriter<'_> for FileAppender {
    type Writer = Self;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

/// Today's UTC date, from the system clock. A clock set before the
/// Unix epoch reads as 1970-01-01 rather than failing.
fn today_utc() -> Date {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() / 86_400);
    date_from_unix_days(days)
}

/// Convert days since 1970-01-01 to a UTC calendar date (Howard
/// Hinnant's civil-from-days algorithm). All arithmetic is `u64`:
/// the day counts involved are far below any overflow, and the final
/// `try_from` conversions are provably in range.
fn date_from_unix_days(days: u64) -> Date {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    Date {
        year: i32::try_from(year).unwrap_or(0),
        month: u32::try_from(month).unwrap_or(0),
        day: u32::try_from(day).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_date_matches_known_days() {
        // Day counts verified with `date -d <date> +%s` / 86400.
        assert_eq!(date_from_unix_days(0), Date { year: 1970, month: 1, day: 1 });
        assert_eq!(date_from_unix_days(10_957), Date { year: 2000, month: 1, day: 1 });
        assert_eq!(date_from_unix_days(11_016), Date { year: 2000, month: 2, day: 29 });
        assert_eq!(date_from_unix_days(19_782), Date { year: 2024, month: 2, day: 29 });
        assert_eq!(date_from_unix_days(20_793), Date { year: 2026, month: 12, day: 6 });
        // 2100 is divisible by 100 but not 400: not a leap year.
        assert_eq!(date_from_unix_days(47_541), Date { year: 2100, month: 3, day: 1 });
    }

    #[test]
    fn write_dated_rolls_over_to_a_new_day() {
        let dir = std::env::temp_dir()
            .join(format!("spectro-file-appender-rollover-{}", std::process::id()));
        let config = FileAppenderConfig::builder()
            .directory(&dir)
            .prefix("roll")
            .rotation(Rotation::Daily)
            .keep_files(0)
            .build();
        let appender = FileAppender::new(&config).expect("appender opens");
        let first = Date { year: 2026, month: 12, day: 6 };
        let second = Date { year: 2026, month: 12, day: 7 };
        appender.lock().write_dated(b"day one\n", first).expect("first write");
        appender.lock().write_dated(b"day two\n", second).expect("second write");
        appender.flush().expect("flush");

        let day_one = fs::read_to_string(dir.join("roll.2026-12-06.log")).expect("day one file");
        let day_two = fs::read_to_string(dir.join("roll.2026-12-07.log")).expect("day two file");
        assert_eq!(day_one, "day one\n");
        assert_eq!(day_two, "day two\n");
        assert_eq!(appender.lock().current.as_ref().expect("open").date, Some(second));
        let _ = fs::remove_dir_all(&dir);
    }
}

//! Rotating file logger for `rtt.log` (5 MiB single rotation, T0.9).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// Default maximum size of `rtt.log` before a single rotation (5 MiB, section 3.3).
pub const DEFAULT_MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Append-only file writer that rotates once (`<path>` -> `<path>.1`) at `max_bytes`.
#[derive(Debug)]
pub struct RotatingFileWriter {
    path: PathBuf,
    backup_path: PathBuf,
    max_bytes: u64,
    current_size: u64,
    file: Option<File>,
}

impl RotatingFileWriter {
    /// Opens or creates `path`, ensuring parent directories exist.
    pub fn open(path: impl Into<PathBuf>, max_bytes: u64) -> io::Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let backup_path = backup_path_for(&path);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let current_size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            path,
            backup_path,
            max_bytes: max_bytes.max(1),
            current_size,
            file: Some(file),
        })
    }

    /// Writes `line` (appending `\n` if absent), rotating once when `max_bytes` would be exceeded.
    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        let needs_newline = !line.ends_with('\n');
        let added_bytes = (line.len() + usize::from(needs_newline)) as u64;

        if self.current_size > 0 && self.current_size.saturating_add(added_bytes) > self.max_bytes {
            self.rotate()?;
        }

        let file = self.ensure_open()?;
        file.write_all(line.as_bytes())?;
        if needs_newline {
            file.write_all(b"\n")?;
        }
        file.flush()?;
        self.current_size = self.current_size.saturating_add(added_bytes);
        Ok(())
    }

    /// Flushes the active log file.
    pub fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }

    /// Returns the rotated backup file path (`<path>.1`).
    #[must_use]
    pub fn backup_path(&self) -> &Path {
        &self.backup_path
    }

    fn ensure_open(&mut self) -> io::Result<&mut File> {
        if self.file.is_none() {
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?;
            self.current_size = file.metadata().map(|m| m.len()).unwrap_or(0);
            self.file = Some(file);
        }
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file handle unavailable"))
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut open_file) = self.file.take() {
            let _ = open_file.flush();
        }
        if self.backup_path.exists() {
            let _ = fs::remove_file(&self.backup_path);
        }
        if self.path.exists() {
            fs::rename(&self.path, &self.backup_path)?;
        }
        let fresh = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.file = Some(fresh);
        self.current_size = 0;
        Ok(())
    }
}

/// Computes the single-rotation backup path (`rtt.log` -> `rtt.log.1`).
#[must_use]
pub fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

/// Global `log::Log` implementation writing timestamped lines to a [`RotatingFileWriter`].
pub struct RttLogger {
    level: LevelFilter,
    writer: Mutex<RotatingFileWriter>,
}

impl RttLogger {
    /// Creates a logger writing to `path` with the given rotation threshold and max level.
    pub fn new(path: impl Into<PathBuf>, max_bytes: u64, level: LevelFilter) -> io::Result<Self> {
        let writer = RotatingFileWriter::open(path, max_bytes)?;
        Ok(Self {
            level,
            writer: Mutex::new(writer),
        })
    }

    /// Formats a log record as a single UTC RFC-3339 timestamped line.
    #[must_use]
    pub fn format_line(level: Level, target: &str, message: &str) -> String {
        let ts = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string());
        format!("[{ts}] [{level}] [{target}] {message}")
    }
}

impl Log for RttLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level
            && !(metadata.target().starts_with("tungstenite") && metadata.level() > Level::Info)
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = Self::format_line(record.level(), record.target(), &record.args().to_string());
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.write_line(&line);
    }

    fn flush(&self) {
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.flush();
    }
}

/// Initializes the global [`log`] backend writing to `<data_dir>/rtt.log` with 5 MiB rotation.
pub fn init_file_logger(log_path: impl Into<PathBuf>, level: LevelFilter) -> io::Result<()> {
    let logger = RttLogger::new(log_path, DEFAULT_MAX_LOG_BYTES, level)?;
    log::set_boxed_logger(Box::new(logger))
        .map(|()| log::set_max_level(level))
        .map_err(|e| io::Error::other(format!("failed to install logger: {e}")))
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_log_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "rtt_log_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn rotating_file_writer_rotates_once_at_threshold() {
        let dir = temp_log_dir("rotate");
        let log_path = dir.join("rtt.log");

        {
            let mut writer = RotatingFileWriter::open(&log_path, 64).expect("open writer");
            writer
                .write_line("line-1-aaaaaaaaaaaaaaaaaaaa")
                .expect("w1");
            writer
                .write_line("line-2-bbbbbbbbbbbbbbbbbbbb")
                .expect("w2");
            assert!(!writer.backup_path().exists());

            // Third line exceeds 64 bytes -> rotates current file to rtt.log.1
            writer
                .write_line("line-3-cccccccccccccccccccc")
                .expect("w3");
            assert!(writer.backup_path().exists());

            let active = fs::read_to_string(&log_path).expect("read active");
            let backup = fs::read_to_string(writer.backup_path()).expect("read backup");
            assert!(active.contains("line-3"));
            assert!(!active.contains("line-1"));
            assert!(backup.contains("line-1"));
            assert!(backup.contains("line-2"));

            // Second rotation overwrites rtt.log.1 (single rotation retained)
            writer
                .write_line("line-4-dddddddddddddddddddd")
                .expect("w4");
            writer
                .write_line("line-5-eeeeeeeeeeeeeeeeeeee")
                .expect("w5");
            let active2 = fs::read_to_string(&log_path).expect("read active 2");
            let backup2 = fs::read_to_string(writer.backup_path()).expect("read backup 2");
            assert!(active2.contains("line-5"));
            assert!(backup2.contains("line-3"));
            assert!(!backup2.contains("line-1"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tungstenite_log_cap_applies_even_to_direct_log_calls() {
        let dir = temp_log_dir("ws");
        let path = dir.join("rtt.log");
        let logger = RttLogger::new(&path, DEFAULT_MAX_LOG_BYTES, LevelFilter::Trace).unwrap();
        for (target, level, allowed) in [
            ("tungstenite", Level::Debug, false),
            ("tungstenite::handshake", Level::Trace, false),
            ("tungstenite", Level::Info, true),
            ("rtt_stt", Level::Trace, true),
        ] {
            let record = Record::builder()
                .target(target)
                .level(level)
                .args(format_args!("marker"))
                .build();
            assert_eq!(logger.enabled(record.metadata()), allowed);
            logger.log(&record);
        }
        drop(logger);
        let log = fs::read_to_string(path).unwrap();
        assert_eq!(log.lines().count(), 2);
        assert!(log.contains("[INFO] [tungstenite] marker"));
        assert!(log.contains("[TRACE] [rtt_stt] marker"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn format_line_includes_timestamp_level_target_and_message() {
        let line = RttLogger::format_line(Level::Warn, "rtt_app::startup", "key missing");
        assert!(line.contains("[WARN]"));
        assert!(line.contains("[rtt_app::startup]"));
        assert!(line.contains("key missing"));
    }
}

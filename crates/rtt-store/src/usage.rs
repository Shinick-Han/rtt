//! Daily USD usage persistence (`usage.json`, implementation plan sections 3.3 and 6.6).

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use serde_json::{Map, Value};

use crate::StoreError;

/// Default wait for `usage.json.lock` before a usage read or write gives up.
pub const DEFAULT_USAGE_LOCK_TIMEOUT: Duration = Duration::from_millis(200);

const USAGE_LOCK_POLL: Duration = Duration::from_millis(5);
const USAGE_FILE_NAME: &str = "usage.json";
const USAGE_LOCK_FILE_NAME: &str = "usage.json.lock";

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Result of loading `usage.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageLoadResult {
    /// Mapping from local date string (`YYYY-MM-DD`) to USD cost.
    pub days: BTreeMap<String, f64>,
    /// User-facing notices generated if the file was corrupted or partially invalid.
    pub notices: Vec<String>,
}

/// Rounds a USD amount to 6 decimal places as required by section 6.6.
#[must_use]
pub fn round_usd_6(usd: f64) -> f64 {
    if !usd.is_finite() {
        return 0.0;
    }
    (usd * 1_000_000.0).round() / 1_000_000.0
}

/// Loads `<data_dir>/usage.json`.
///
/// Missing files produce an empty map with no notices. Corrupted files fall back to an
/// empty map (or keep valid entries) and return a notice instead of failing.
#[must_use]
pub fn load_usage(data_dir: &Path) -> UsageLoadResult {
    let path = data_dir.join("usage.json");
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return UsageLoadResult::default(),
        Err(err) => {
            log::warn!("failed to read usage.json: {err}");
            return UsageLoadResult {
                days: BTreeMap::new(),
                notices: vec![format!("Could not read usage.json; starting from 0: {err}")],
            };
        }
    };

    let value: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            log::warn!("usage.json parse error: {err}");
            return UsageLoadResult {
                days: BTreeMap::new(),
                notices: vec![format!("usage.json is corrupted; starting from 0: {err}")],
            };
        }
    };

    let Some(obj) = value.as_object() else {
        log::warn!("usage.json root is not a JSON object");
        return UsageLoadResult {
            days: BTreeMap::new(),
            notices: vec!["usage.json has an invalid format; starting from 0.".to_string()],
        };
    };

    collect_days(obj)
}

fn collect_days(obj: &Map<String, Value>) -> UsageLoadResult {
    let mut days = BTreeMap::new();
    let mut bad_entries = 0usize;
    for (day, val) in obj {
        if let Some(usd) = valid_usd(val) {
            days.insert(day.clone(), usd);
        } else {
            bad_entries += 1;
        }
    }

    let mut notices = Vec::new();
    if bad_entries > 0 {
        log::warn!("skipped {bad_entries} invalid entries in usage.json");
        notices.push(format!(
            "Skipped {bad_entries} invalid entries in usage.json."
        ));
    }

    UsageLoadResult { days, notices }
}

fn valid_usd(val: &Value) -> Option<f64> {
    val.as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(round_usd_6)
}

/// Loads `<data_dir>/usage.json`, failing instead of falling back when it cannot be read.
///
/// A missing file is an empty map. Invalid entries inside a valid JSON object are skipped with a
/// notice. Never creates files or directories.
pub fn load_usage_strict(data_dir: &Path) -> Result<UsageLoadResult, StoreError> {
    let _lock = lock_existing_shared(data_dir, DEFAULT_USAGE_LOCK_TIMEOUT, None)?;
    Ok(collect_days(&read_usage_object(data_dir)?))
}

/// Loads the persisted cost of `day`, waiting at most `lock_timeout` for the usage lock.
///
/// A missing file or day is `0.0`; an unreadable file or an invalid value for `day` is an error.
/// A stopped `stop` token ends the lock wait with [`ErrorKind::Interrupted`].
pub fn load_day_cost_strict_within(
    data_dir: &Path,
    day: &str,
    lock_timeout: Duration,
    stop: Option<&StopToken>,
) -> Result<f64, StoreError> {
    let _lock = lock_existing_shared(data_dir, lock_timeout, stop)?;
    day_cost(&read_usage_object(data_dir)?, data_dir, day)
}

/// [`load_day_cost_strict_within`] with [`DEFAULT_USAGE_LOCK_TIMEOUT`] and no stop token.
pub fn load_day_cost_strict(data_dir: &Path, day: &str) -> Result<f64, StoreError> {
    load_day_cost_strict_within(data_dir, day, DEFAULT_USAGE_LOCK_TIMEOUT, None)
}

/// Adds `delta_usd` to `day` under the cross-process usage lock and returns the day's new total.
///
/// Every other key in `usage.json` is kept as is, and a file or `day` value that cannot be read is
/// an error that leaves the file untouched. A `delta_usd` that is not positive and finite writes
/// nothing and returns the current total. `lock_timeout` and `stop` bound the lock wait as in
/// [`load_day_cost_strict_within`].
pub fn add_day_cost_within(
    data_dir: &Path,
    day: &str,
    delta_usd: f64,
    lock_timeout: Duration,
    stop: Option<&StopToken>,
) -> Result<f64, StoreError> {
    if !delta_usd.is_finite() || delta_usd <= 0.0 {
        return load_day_cost_strict_within(data_dir, day, lock_timeout, stop);
    }

    fs::create_dir_all(data_dir).map_err(io_error(data_dir))?;
    let lock_path = data_dir.join(USAGE_LOCK_FILE_NAME);
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(io_error(&lock_path))?;
    acquire_lock_with_timeout(&lock, true, &lock_path, lock_timeout, stop)?;

    let mut map = read_usage_object(data_dir)?;
    let updated = round_usd_6(day_cost(&map, data_dir, day)? + delta_usd);
    map.insert(day.to_string(), Value::from(updated));
    write_usage_file(data_dir, &serde_json::to_string_pretty(&map)?)?;
    Ok(updated)
}

/// [`add_day_cost_within`] with [`DEFAULT_USAGE_LOCK_TIMEOUT`] and no stop token.
pub fn add_day_cost(data_dir: &Path, day: &str, delta_usd: f64) -> Result<f64, StoreError> {
    add_day_cost_within(data_dir, day, delta_usd, DEFAULT_USAGE_LOCK_TIMEOUT, None)
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Polls for the lock on `file`; it is released when `file` is dropped.
fn acquire_lock_with_timeout(
    file: &File,
    exclusive: bool,
    path: &Path,
    timeout: Duration,
    stop: Option<&StopToken>,
) -> Result<(), StoreError> {
    let started = Instant::now();
    loop {
        if stop.is_some_and(StopToken::is_stopped) {
            return Err(io_error(path)(io::Error::new(
                ErrorKind::Interrupted,
                "usage.json.lock wait cancelled",
            )));
        }
        let attempt = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match attempt {
            Ok(()) => return Ok(()),
            Err(TryLockError::Error(source)) => return Err(io_error(path)(source)),
            Err(TryLockError::WouldBlock) => {}
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(io_error(path)(io::Error::new(
                ErrorKind::TimedOut,
                "timed out waiting for usage.json.lock",
            )));
        }
        thread::sleep(USAGE_LOCK_POLL.min(remaining));
    }
}

/// Takes the shared lock when `usage.json.lock` exists, without creating it.
fn lock_existing_shared(
    data_dir: &Path,
    timeout: Duration,
    stop: Option<&StopToken>,
) -> Result<Option<File>, StoreError> {
    let path = data_dir.join(USAGE_LOCK_FILE_NAME);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_error(&path)(source)),
    };
    acquire_lock_with_timeout(&file, false, &path, timeout, stop)?;
    Ok(Some(file))
}

fn read_usage_object(data_dir: &Path) -> Result<Map<String, Value>, StoreError> {
    let path = data_dir.join(USAGE_FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(source) => return Err(io_error(&path)(source)),
    };
    match serde_json::from_str(&raw)? {
        Value::Object(map) => Ok(map),
        _ => Err(io_error(&path)(io::Error::new(
            ErrorKind::InvalidData,
            "usage.json root is not a JSON object",
        ))),
    }
}

fn day_cost(map: &Map<String, Value>, data_dir: &Path, day: &str) -> Result<f64, StoreError> {
    let Some(val) = map.get(day) else {
        return Ok(0.0);
    };
    valid_usd(val).ok_or_else(|| {
        io_error(&data_dir.join(USAGE_FILE_NAME))(io::Error::new(
            ErrorKind::InvalidData,
            format!("usage.json has an invalid value for {day}"),
        ))
    })
}

/// Updates a single local day's cost in `<data_dir>/usage.json` while preserving other days.
///
/// Values are rounded to 6 decimal places and written atomically via a temporary file rename.
pub fn save_day_cost(data_dir: &Path, day: &str, usd: f64) -> Result<(), StoreError> {
    let mut data = load_usage(data_dir).days;
    data.insert(day.to_string(), round_usd_6(usd));
    save_usage_map(data_dir, &data)
}

/// Atomically writes the full `YYYY-MM-DD -> USD` map to `<data_dir>/usage.json`.
pub fn save_usage_map(data_dir: &Path, data: &BTreeMap<String, f64>) -> Result<(), StoreError> {
    fs::create_dir_all(data_dir).map_err(|source| StoreError::Io {
        path: data_dir.to_path_buf(),
        source,
    })?;

    let rounded: BTreeMap<&str, f64> = data
        .iter()
        .map(|(k, v)| (k.as_str(), round_usd_6(*v)))
        .collect();
    write_usage_file(data_dir, &serde_json::to_string_pretty(&rounded)?)
}

/// Replaces `usage.json` atomically via a synced temporary file and rename.
fn write_usage_file(data_dir: &Path, serialized: &str) -> Result<(), StoreError> {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("usage.json.tmp.{}.{seq}", std::process::id());
    let tmp_path = data_dir.join(tmp_name);
    let final_path = data_dir.join(USAGE_FILE_NAME);

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io {
            path: tmp_path,
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io {
            path: final_path,
            source,
        });
    }

    Ok(())
}

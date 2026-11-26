//! Daily USD usage persistence (`usage.json`, implementation plan sections 3.3 and 6.6).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::StoreError;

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

    let mut days = BTreeMap::new();
    let mut bad_entries = 0usize;
    for (day, val) in obj {
        if let Some(n) = val.as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
            days.insert(day.clone(), round_usd_6(n));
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
    let serialized = serde_json::to_string_pretty(&rounded)?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("usage.json.tmp.{}.{seq}", std::process::id());
    let tmp_path = data_dir.join(tmp_name);
    let final_path = data_dir.join("usage.json");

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

//! Resilient configuration loader and writer for `<data_dir>/tui.json` (S-1, S-9).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_session_core::{CaptureSource, WorkMode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::SessionError;

static CONFIG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default caption latency offset subtracted from recording/playback timeline (ms).
pub const DEFAULT_CAPTION_LATENCY_MS: u64 = 1_500;

/// Persisted TUI session preferences loaded from `<data_dir>/tui.json` (S-9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TuiConfig {
    /// Custom sessions root directory; if `None`, resolved via [`default_sessions_dir`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions_dir: Option<PathBuf>,
    /// Preferred audio capture source for recording.
    #[serde(default)]
    pub record_source: CaptureSource,
    /// Preferred recording channel count (`1` for mono, `2` for stereo).
    #[serde(default = "default_record_channels")]
    pub record_channels: u16,
    /// Latency subtracted when stamping the start position of a new sentence (ms).
    #[serde(default = "default_caption_latency_ms")]
    pub caption_latency_ms: u64,
    /// Initial operating mode when not overridden by CLI flags.
    #[serde(default)]
    pub default_mode: WorkMode,
    /// Most recently opened external file directory for the file browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_open_dir: Option<PathBuf>,
}

const fn default_record_channels() -> u16 {
    1
}

const fn default_caption_latency_ms() -> u64 {
    DEFAULT_CAPTION_LATENCY_MS
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            sessions_dir: None,
            record_source: CaptureSource::SystemOutput,
            record_channels: 1,
            caption_latency_ms: DEFAULT_CAPTION_LATENCY_MS,
            default_mode: WorkMode::Translate,
            last_open_dir: None,
        }
    }
}

impl TuiConfig {
    /// Resolves the effective sessions directory using S-1 rules.
    #[must_use]
    pub fn resolved_sessions_dir(&self, user_profile: Option<&Path>, data_dir: &Path) -> PathBuf {
        match &self.sessions_dir {
            Some(dir) if !dir.as_os_str().is_empty() => dir.clone(),
            _ => default_sessions_dir(user_profile, data_dir),
        }
    }
}

/// Result of loading `<data_dir>/tui.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiConfigLoadResult {
    /// Parsed configuration with defaults applied for missing or invalid fields.
    pub config: TuiConfig,
    /// User-facing notices generated if `tui.json` was corrupt or had invalid field values.
    pub notices: Vec<String>,
}

/// Computes the default sessions directory per S-1:
/// `%USERPROFILE%\Documents\RTT` when `%USERPROFILE%\Documents` exists, otherwise `<data_dir>\sessions`.
#[must_use]
pub fn default_sessions_dir(user_profile: Option<&Path>, data_dir: &Path) -> PathBuf {
    if let Some(profile) = user_profile {
        let documents = profile.join("Documents");
        if documents.is_dir() {
            return documents.join("RTT");
        }
    }
    data_dir.join("sessions")
}

/// Computes the default sessions directory using the current process's `USERPROFILE` environment variable.
#[must_use]
pub fn resolve_default_sessions_dir(data_dir: &Path) -> PathBuf {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    default_sessions_dir(profile.as_deref(), data_dir)
}

/// Loads `<data_dir>/tui.json` with resilient per-field fallback (S-9).
///
/// Missing files silently return [`TuiConfig::default`] with no notices.
#[must_use]
pub fn load_tui_config(data_dir: &Path) -> TuiConfigLoadResult {
    let path = data_dir.join("tui.json");
    match fs::read_to_string(&path) {
        Ok(raw) => parse_tui_config_str(&raw),
        Err(err) if err.kind() == ErrorKind::NotFound => TuiConfigLoadResult {
            config: TuiConfig::default(),
            notices: Vec::new(),
        },
        Err(err) => {
            log::warn!("failed to read tui.json (kind={:?})", err.kind());
            TuiConfigLoadResult {
                config: TuiConfig::default(),
                notices: vec!["tui.json을 읽지 못해 기본값을 사용합니다.".to_string()],
            }
        }
    }
}

/// Parses a JSON string into [`TuiConfigLoadResult`], ignoring unknown keys and falling back per field.
#[must_use]
pub fn parse_tui_config_str(raw: &str) -> TuiConfigLoadResult {
    let mut notices = Vec::new();
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => {
            log::warn!("tui.json parse error; using defaults");
            notices.push("tui.json이 손상되어 기본값을 사용합니다.".to_string());
            return TuiConfigLoadResult {
                config: TuiConfig::default(),
                notices,
            };
        }
    };

    let Some(obj) = value.as_object() else {
        log::warn!("tui.json root is not a JSON object; using defaults");
        notices.push("tui.json 형식이 올바르지 않아 기본값을 사용합니다.".to_string());
        return TuiConfigLoadResult {
            config: TuiConfig::default(),
            notices,
        };
    };

    let mut cfg = TuiConfig::default();

    parse_optional_path(obj, "sessions_dir", &mut cfg.sessions_dir, &mut notices);
    parse_capture_source(obj, "record_source", &mut cfg.record_source, &mut notices);
    parse_record_channels(
        obj,
        "record_channels",
        &mut cfg.record_channels,
        &mut notices,
    );
    parse_u64(
        obj,
        "caption_latency_ms",
        &mut cfg.caption_latency_ms,
        &mut notices,
    );
    parse_work_mode(obj, "default_mode", &mut cfg.default_mode, &mut notices);
    parse_optional_path(obj, "last_open_dir", &mut cfg.last_open_dir, &mut notices);

    TuiConfigLoadResult {
        config: cfg,
        notices,
    }
}

/// Atomically writes `config` to `<data_dir>/tui.json`.
pub fn save_tui_config(data_dir: &Path, config: &TuiConfig) -> Result<(), SessionError> {
    let value = serde_json::to_value(config)?;
    write_tui_json_value(data_dir, &value)
}

/// Updates a single top-level `key` inside `<data_dir>/tui.json` while preserving unknown keys (R1-10).
///
/// Returns `Ok(true)` if the file was updated, or `Ok(false)` without overwriting if an existing
/// `tui.json` is corrupt or not a JSON object.
pub fn update_tui_config_key(
    data_dir: &Path,
    key: &str,
    value: Value,
) -> Result<bool, SessionError> {
    let path = data_dir.join("tui.json");
    let mut map = match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(obj)) => obj,
            Ok(_) => {
                log::warn!("tui.json root is not a JSON object; refusing to overwrite");
                return Ok(false);
            }
            Err(_) => {
                log::warn!("tui.json is corrupt; refusing to overwrite");
                return Ok(false);
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Map::new(),
        Err(source) => {
            return Err(SessionError::Io {
                op: "read(tui.json)",
                source,
            });
        }
    };

    map.insert(key.to_string(), value);
    write_tui_json_value(data_dir, &Value::Object(map))?;
    Ok(true)
}

fn write_tui_json_value(data_dir: &Path, value: &Value) -> Result<(), SessionError> {
    fs::create_dir_all(data_dir).map_err(|source| SessionError::Io {
        op: "create_dir_all(data_dir)",
        source,
    })?;
    let serialized = serde_json::to_string_pretty(value)?;
    let seq = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = data_dir.join(format!("tui.json.tmp.{}.{seq}", std::process::id()));
    let final_path = data_dir.join("tui.json");

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::Io {
            op: "write(tui.json.tmp)",
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::Io {
            op: "rename(tui.json)",
            source,
        });
    }

    Ok(())
}

fn push_invalid_field_notice(notices: &mut Vec<String>, key: &str) {
    log::warn!("tui.json key '{key}' is invalid; using default");
    notices.push(format!(
        "tui.json의 '{key}' 값이 올바르지 않아 기본값을 사용합니다."
    ));
}

fn parse_optional_path(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut Option<PathBuf>,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if val.is_null() {
        *target = None;
    } else if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            *target = None;
        } else {
            *target = Some(PathBuf::from(trimmed));
        }
    } else {
        push_invalid_field_notice(notices, key);
    }
}

fn parse_capture_source(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut CaptureSource,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    match serde_json::from_value::<CaptureSource>(val.clone()) {
        Ok(src) => *target = src,
        Err(_) => push_invalid_field_notice(notices, key),
    }
}

fn parse_record_channels(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut u16,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    match val.as_u64() {
        Some(1) => *target = 1,
        Some(2) => *target = 2,
        _ => push_invalid_field_notice(notices, key),
    }
}

fn parse_u64(obj: &Map<String, Value>, key: &str, target: &mut u64, notices: &mut Vec<String>) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if let Some(n) = val.as_u64() {
        *target = n;
    } else {
        push_invalid_field_notice(notices, key);
    }
}

fn parse_work_mode(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut WorkMode,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if let Some(s) = val.as_str() {
        if let Some(mode) = WorkMode::parse(s) {
            *target = mode;
            return;
        }
    }
    push_invalid_field_notice(notices, key);
}

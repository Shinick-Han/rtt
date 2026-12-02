//! Resilient configuration loader and writer for `<data_dir>/tui.json` (S-1, S-9, MS-12).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::Lang;
use rtt_session_core::{CaptureSource, MicMode, SpeakerParams, WorkMode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::SessionError;

static CONFIG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default caption latency offset subtracted from recording/playback timeline (ms).
pub const DEFAULT_CAPTION_LATENCY_MS: u64 = 1_500;

/// Minimum allowed pane size percentage in `<data_dir>/tui.json` (`say-plan` 3.5).
pub const LAYOUT_PCT_MIN: u8 = 10;

/// Maximum allowed pane size percentage in `<data_dir>/tui.json` (`say-plan` 3.5).
pub const LAYOUT_PCT_MAX: u8 = 90;

/// Persisted Live tab pane size percentages from `<data_dir>/tui.json` (`say-plan` 3.5, `notesplit-plan` 3.3).
///
/// Each field is `None` when not customized (or reset to default), allowing the layout
/// engine to preserve exact default pane sizing until the user drags a splitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TuiLayoutConfig {
    /// Notes pane width percentage in wide side-by-side layout (`10..=90`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_width: Option<u8>,
    /// Notes pane height percentage in narrow stacked layout (`10..=90`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_height: Option<u8>,
    /// Say pane height percentage (`10..=90`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say_height: Option<u8>,
    /// Summary sub-pane height percentage inside Notes in wide layout (`10..=90`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_height: Option<u8>,
    /// Summary sub-pane width percentage inside Notes in narrow layout (`10..=90`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_width: Option<u8>,
}

impl TuiLayoutConfig {
    /// Returns `true` when no pane size override is set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.notes_width.is_none()
            && self.notes_height.is_none()
            && self.say_height.is_none()
            && self.summary_height.is_none()
            && self.summary_width.is_none()
    }
}

/// Persisted TUI session preferences loaded from `<data_dir>/tui.json` (S-9, MS-12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Initial microphone mode when not overridden by `--mic` (MS-12).
    #[serde(default)]
    pub default_mic: MicMode,
    /// Voice-activity metering and speaker attribution parameters (MS-12).
    #[serde(default)]
    pub speaker: SpeakerParams,
    /// Most recently opened external file directory for the file browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_open_dir: Option<PathBuf>,
    /// Preferred translation and reply-gloss language (defaults to Korean).
    #[serde(default = "default_target_language")]
    pub target_language: Lang,
    /// Mouse input (liveui-plan M-10).
    #[serde(default = "default_true")]
    pub mouse: bool,
    /// Notes pane shown in the Live tab (liveui-plan L-6).
    #[serde(default = "default_true")]
    pub notes_pane: bool,
    /// Optional custom key bindings overriding the configurable shortcuts (`split-plan` 5.1).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
    /// Optional persisted Live tab pane size percentages (`say-plan` 3.5).
    #[serde(default, skip_serializing_if = "TuiLayoutConfig::is_empty")]
    pub layout: TuiLayoutConfig,
}

const fn default_record_channels() -> u16 {
    1
}

const fn default_caption_latency_ms() -> u64 {
    DEFAULT_CAPTION_LATENCY_MS
}

const fn default_target_language() -> Lang {
    Lang::Ko
}

const fn default_true() -> bool {
    true
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            sessions_dir: None,
            record_source: CaptureSource::SystemOutput,
            record_channels: 1,
            caption_latency_ms: DEFAULT_CAPTION_LATENCY_MS,
            default_mode: WorkMode::Translate,
            default_mic: MicMode::Off,
            speaker: SpeakerParams::default(),
            last_open_dir: None,
            target_language: Lang::Ko,
            mouse: true,
            notes_pane: true,
            keys: BTreeMap::new(),
            layout: TuiLayoutConfig::default(),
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
#[derive(Debug, Clone, PartialEq)]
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

/// Loads `<data_dir>/tui.json` with resilient per-field fallback (S-9, MS-12).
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
                notices: vec!["Could not read tui.json; using defaults.".to_string()],
            }
        }
    }
}

/// Strips at most one leading UTF-8 BOM (`U+FEFF`, bytes `EF BB BF`) from `raw`.
fn strip_utf8_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
}

/// Parses a JSON string into [`TuiConfigLoadResult`], ignoring unknown keys and falling back per field.
#[must_use]
pub fn parse_tui_config_str(raw: &str) -> TuiConfigLoadResult {
    let mut notices = Vec::new();
    let value: Value = match serde_json::from_str(strip_utf8_bom(raw)) {
        Ok(v) => v,
        Err(_) => {
            log::warn!("tui.json parse error; using defaults");
            notices.push("tui.json is corrupted; using defaults.".to_string());
            return TuiConfigLoadResult {
                config: TuiConfig::default(),
                notices,
            };
        }
    };

    let Some(obj) = value.as_object() else {
        log::warn!("tui.json root is not a JSON object; using defaults");
        notices.push("tui.json has an invalid format; using defaults.".to_string());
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
    parse_mic_mode(obj, "default_mic", &mut cfg.default_mic, &mut notices);
    parse_speaker_params(obj, &mut cfg.speaker, &mut notices);
    parse_optional_path(obj, "last_open_dir", &mut cfg.last_open_dir, &mut notices);
    parse_target_language(
        obj,
        "target_language",
        &mut cfg.target_language,
        &mut notices,
    );
    parse_bool(obj, "mouse", &mut cfg.mouse, &mut notices);
    parse_bool(obj, "notes_pane", &mut cfg.notes_pane, &mut notices);
    parse_keys(obj, "keys", &mut cfg.keys, &mut notices);
    parse_layout(obj, "layout", &mut cfg.layout, &mut notices);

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

fn read_tui_json_object(data_dir: &Path) -> Result<Option<Map<String, Value>>, SessionError> {
    let path = data_dir.join("tui.json");
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Value>(strip_utf8_bom(&raw)) {
            Ok(Value::Object(obj)) => Ok(Some(obj)),
            Ok(_) => {
                log::warn!("tui.json root is not a JSON object; refusing to overwrite");
                Ok(None)
            }
            Err(_) => {
                log::warn!("tui.json is corrupt; refusing to overwrite");
                Ok(None)
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(Some(Map::new())),
        Err(source) => Err(SessionError::Io {
            op: "read(tui.json)",
            source,
        }),
    }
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
    let Some(mut map) = read_tui_json_object(data_dir)? else {
        return Ok(false);
    };

    map.insert(key.to_string(), value);
    write_tui_json_value(data_dir, &Value::Object(map))?;
    Ok(true)
}

/// Updates `speaker.translate_me` inside `<data_dir>/tui.json` while preserving all other
/// top-level keys and sibling keys inside `speaker` (`langfix-plan` LF-M1).
///
/// Returns `Ok(true)` if the file was updated, or `Ok(false)` without overwriting if an existing
/// `tui.json` is corrupt or not a JSON object.
pub fn update_tui_speaker_translate_me(
    data_dir: &Path,
    enabled: bool,
) -> Result<bool, SessionError> {
    let Some(mut root) = read_tui_json_object(data_dir)? else {
        return Ok(false);
    };
    let mut speaker_map = match root.remove("speaker") {
        Some(Value::Object(existing)) => existing,
        _ => Map::new(),
    };
    speaker_map.insert("translate_me".to_string(), Value::Bool(enabled));
    root.insert("speaker".to_string(), Value::Object(speaker_map));
    write_tui_json_value(data_dir, &Value::Object(root))?;
    Ok(true)
}

/// Updates the `layout` section inside `<data_dir>/tui.json` while preserving all other
/// top-level keys and any unknown keys inside `layout` (`say-plan` 3.5).
///
/// Fields set to `None` are removed so resetting a splitter returns it to default sizing.
/// When no keys remain in `layout`, the top-level `layout` key is omitted.
/// Returns `Ok(true)` if the file was updated, or `Ok(false)` without overwriting if an
/// existing `tui.json` is corrupt or not a JSON object.
pub fn update_tui_layout_config(
    data_dir: &Path,
    layout: &TuiLayoutConfig,
) -> Result<bool, SessionError> {
    let Some(mut root) = read_tui_json_object(data_dir)? else {
        return Ok(false);
    };

    let mut layout_map = match root.remove("layout") {
        Some(Value::Object(existing)) => existing,
        _ => Map::new(),
    };
    set_or_remove_layout_pct(&mut layout_map, "notes_width", layout.notes_width);
    set_or_remove_layout_pct(&mut layout_map, "notes_height", layout.notes_height);
    set_or_remove_layout_pct(&mut layout_map, "say_height", layout.say_height);
    set_or_remove_layout_pct(&mut layout_map, "summary_height", layout.summary_height);
    set_or_remove_layout_pct(&mut layout_map, "summary_width", layout.summary_width);

    if !layout_map.is_empty() {
        root.insert("layout".to_string(), Value::Object(layout_map));
    }

    write_tui_json_value(data_dir, &Value::Object(root))?;
    Ok(true)
}

fn set_or_remove_layout_pct(map: &mut Map<String, Value>, field: &str, value: Option<u8>) {
    if let Some(pct) = value {
        let clamped = pct.clamp(LAYOUT_PCT_MIN, LAYOUT_PCT_MAX);
        map.insert(field.to_string(), Value::from(clamped));
    } else {
        map.remove(field);
    }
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
    notices.push(format!("Invalid '{key}' value in tui.json; using default."));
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

fn parse_bool(obj: &Map<String, Value>, key: &str, target: &mut bool, notices: &mut Vec<String>) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if let Some(b) = val.as_bool() {
        *target = b;
    } else {
        push_invalid_field_notice(notices, key);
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

fn parse_mic_mode(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut MicMode,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if let Some(s) = val.as_str() {
        if let Some(mode) = MicMode::parse(s) {
            *target = mode;
            return;
        }
    }
    push_invalid_field_notice(notices, key);
}

fn parse_target_language(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut Lang,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    if let Some(s) = val.as_str() {
        if let Some(lang) = Lang::from_code(s.trim()) {
            *target = lang;
            return;
        }
    }
    push_invalid_field_notice(notices, key);
}

fn parse_keys(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut BTreeMap<String, String>,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    let Some(map) = val.as_object() else {
        push_invalid_field_notice(notices, key);
        return;
    };
    for (action, raw) in map {
        if let Some(spec) = raw.as_str() {
            target.insert(action.clone(), spec.to_string());
        } else {
            log::warn!("tui.json keys.{action} is not a string; ignoring");
            notices.push(format!("Key setting ignored: {action} (expected a string)"));
        }
    }
}

fn parse_layout(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut TuiLayoutConfig,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get(key) else {
        return;
    };
    let Some(map) = val.as_object() else {
        push_invalid_field_notice(notices, key);
        return;
    };
    parse_layout_pct(map, "notes_width", &mut target.notes_width, notices);
    parse_layout_pct(map, "notes_height", &mut target.notes_height, notices);
    parse_layout_pct(map, "say_height", &mut target.say_height, notices);
    parse_layout_pct(map, "summary_height", &mut target.summary_height, notices);
    parse_layout_pct(map, "summary_width", &mut target.summary_width, notices);
}

fn parse_layout_pct(
    map: &Map<String, Value>,
    field: &str,
    target: &mut Option<u8>,
    notices: &mut Vec<String>,
) {
    let Some(val) = map.get(field) else {
        return;
    };
    if let Some(n) = val
        .as_u64()
        .filter(|&n| n >= u64::from(LAYOUT_PCT_MIN) && n <= u64::from(LAYOUT_PCT_MAX))
    {
        *target = Some(n as u8);
    } else {
        log::warn!("tui.json layout.{field} is invalid ({val}); using default");
        notices.push(format!(
            "Layout setting ignored: {field} = {val} (expected {LAYOUT_PCT_MIN}\u{2013}{LAYOUT_PCT_MAX})"
        ));
    }
}

fn parse_speaker_params(
    obj: &Map<String, Value>,
    target: &mut SpeakerParams,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get("speaker") else {
        return;
    };
    let Some(map) = val.as_object() else {
        push_invalid_field_notice(notices, "speaker");
        return;
    };

    let defaults = SpeakerParams::default();

    if let Some(v) = map.get("floor_margin_db") {
        if let Some(n) = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
            target.floor_margin_db = n as f32;
        } else {
            push_invalid_field_notice(notices, "speaker.floor_margin_db");
        }
    }
    if let Some(v) = map.get("abs_floor_db") {
        if let Some(n) = v.as_f64().filter(|n| n.is_finite() && *n <= 0.0) {
            target.abs_floor_db = n as f32;
        } else {
            push_invalid_field_notice(notices, "speaker.abs_floor_db");
        }
    }
    if let Some(v) = map.get("lag_min_ms") {
        if let Some(n) = v.as_u64() {
            target.lag_min_ms = n;
        } else {
            push_invalid_field_notice(notices, "speaker.lag_min_ms");
        }
    }
    if let Some(v) = map.get("lag_max_ms") {
        if let Some(n) = v.as_u64() {
            target.lag_max_ms = n;
        } else {
            push_invalid_field_notice(notices, "speaker.lag_max_ms");
        }
    }
    if let Some(v) = map.get("min_voiced_ms") {
        if let Some(n) = v.as_u64() {
            target.min_voiced_ms = n;
        } else {
            push_invalid_field_notice(notices, "speaker.min_voiced_ms");
        }
    }
    if let Some(v) = map.get("dominance") {
        if let Some(n) = v.as_f64().filter(|n| n.is_finite() && *n > 0.0) {
            target.dominance = n as f32;
        } else {
            push_invalid_field_notice(notices, "speaker.dominance");
        }
    }
    if let Some(v) = map.get("translate_me") {
        if let Some(b) = v.as_bool() {
            target.translate_me = b;
        } else {
            push_invalid_field_notice(notices, "speaker.translate_me");
        }
    }

    // MS-12: lag_max_ms must be strictly greater than lag_min_ms.
    if target.lag_max_ms <= target.lag_min_ms {
        target.lag_min_ms = defaults.lag_min_ms;
        target.lag_max_ms = defaults.lag_max_ms;
        push_invalid_field_notice(notices, "speaker.lag_max_ms");
    }
}

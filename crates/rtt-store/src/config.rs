//! Resilient configuration loader for `config.json` (implementation plan section 6.7).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::config::{MAX_REVIEW_POLL_S, MIN_NOTES_INTERVAL_S, MIN_REVIEW_POLL_S};
use rtt_core::{
    CliAgentKind, Config, NotesExport, Price, PriceTable, Provider, ReplyBackend, SttBackend,
};
use serde_json::{Map, Value};

use crate::StoreError;

static CONFIG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Result of loading `config.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoadResult {
    /// Loaded configuration with defaults applied for missing or invalid fields.
    pub config: Config,
    /// User-facing notices describing malformed JSON or invalid field types.
    pub notices: Vec<String>,
}

/// Loads `<data_dir>/config.json`.
///
/// Missing files silently produce [`Config::default`] without creating the file.
/// Malformed JSON or fields with invalid types fall back to their defaults and emit notices.
#[must_use]
pub fn load_config(data_dir: &Path) -> ConfigLoadResult {
    let path = data_dir.join("config.json");
    match fs::read_to_string(&path) {
        Ok(raw) => parse_config_str(&raw),
        Err(err) if err.kind() == ErrorKind::NotFound => ConfigLoadResult {
            config: Config::default(),
            notices: Vec::new(),
        },
        Err(err) => {
            log::warn!("failed to read config.json: {err}");
            ConfigLoadResult {
                config: Config::default(),
                notices: vec![format!("Could not read config.json; using defaults: {err}")],
            }
        }
    }
}

/// Parses a JSON string into [`ConfigLoadResult`], validating each known field independently.
///
/// A leading UTF-8 BOM is ignored. Unknown keys are ignored. Fields with wrong types or invalid
/// values fall back to their defaults and append a notice.
#[must_use]
pub fn parse_config_str(raw: &str) -> ConfigLoadResult {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut notices = Vec::new();
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(err) => {
            log::warn!("config.json parse error: {err}");
            notices.push(format!(
                "Could not parse config.json; using defaults: {err}"
            ));
            return ConfigLoadResult {
                config: Config::default(),
                notices,
            };
        }
    };

    let Some(obj) = value.as_object() else {
        log::warn!("config.json root is not a JSON object");
        notices.push("config.json root is not a JSON object; using defaults.".to_string());
        return ConfigLoadResult {
            config: Config::default(),
            notices,
        };
    };

    let mut cfg = Config::default();

    if let Some(value) = obj.get("stt_backend") {
        if let Some(backend) = value.as_str().and_then(SttBackend::parse) {
            cfg.stt_backend = backend;
        } else {
            push_field_notice(
                &mut notices,
                "stt_backend",
                "live-captions, openai or soniox",
            );
        }
    }
    parse_trimmed_string_allow_empty(obj, "stt_model", &mut cfg.stt_model, &mut notices);

    parse_non_empty_string(obj, "api_base", &mut cfg.api_base, &mut notices);
    if let Some(val) = obj.get("provider") {
        if let Some(provider) = val.as_str().and_then(Provider::from_code) {
            cfg.provider = provider;
        } else {
            push_field_notice(&mut notices, "provider", "a supported provider code");
        }
    } else if let Some(openai_default) = Provider::OpenAi.base_url() {
        if cfg.api_base.trim_end_matches('/') != openai_default {
            cfg.provider = Provider::Custom;
        }
    }
    parse_non_empty_string(
        obj,
        "translate_model",
        &mut cfg.translate_model,
        &mut notices,
    );
    parse_extra_map(
        obj,
        "translate_extra",
        &mut cfg.translate_extra,
        &mut notices,
    );
    parse_non_empty_string(obj, "reply_model", &mut cfg.reply_model, &mut notices);
    if let Some(value) = obj.get("reply_backend") {
        match serde_json::from_value::<ReplyBackend>(value.clone()) {
            Ok(ReplyBackend::Api) => (),
            Ok(
                ref backend @ ReplyBackend::CliSession {
                    agent,
                    ref session_id,
                    ref session_path,
                    tool_mode,
                    ..
                },
            ) if !session_id.trim().is_empty()
                && session_id.trim() != "last"
                && agent.supports_tool_mode(tool_mode)
                && (agent != CliAgentKind::Pi || session_path.is_some()) =>
            {
                cfg.reply_backend = backend.clone()
            }
            _ => push_field_notice(
                &mut notices,
                "reply_backend",
                "API or a concrete CLI session with supported tools",
            ),
        }
    }
    parse_extra_map(obj, "reply_extra", &mut cfg.reply_extra, &mut notices);
    parse_prices(obj, &mut cfg.prices, &mut notices);
    parse_string(obj, "hotkey", &mut cfg.hotkey, &mut notices);
    parse_usize(obj, "context_pairs", &mut cfg.context_pairs, &mut notices);
    parse_u64(
        obj,
        "reply_context_seconds",
        &mut cfg.reply_context_seconds,
        &mut notices,
    );
    parse_usize(
        obj,
        "reply_context_lines",
        &mut cfg.reply_context_lines,
        &mut notices,
    );
    parse_bool(
        obj,
        "partial_translation",
        &mut cfg.partial_translation,
        &mut notices,
    );
    parse_u64(
        obj,
        "partial_interval_ms",
        &mut cfg.partial_interval_ms,
        &mut notices,
    );
    parse_usize(
        obj,
        "partial_min_chars",
        &mut cfg.partial_min_chars,
        &mut notices,
    );
    parse_optional_non_negative_f64(obj, "max_hourly_usd", &mut cfg.max_hourly_usd, &mut notices);
    parse_u64(
        obj,
        "poll_interval_ms",
        &mut cfg.poll_interval_ms,
        &mut notices,
    );
    parse_bool(
        obj,
        "hide_live_captions",
        &mut cfg.hide_live_captions,
        &mut notices,
    );
    parse_bool(
        obj,
        "history_enabled",
        &mut cfg.history_enabled,
        &mut notices,
    );
    parse_u32(
        obj,
        "history_retention_days",
        &mut cfg.history_retention_days,
        &mut notices,
    );
    parse_bool(obj, "always_on_top", &mut cfg.always_on_top, &mut notices);
    parse_bool(obj, "notes_enabled", &mut cfg.notes_enabled, &mut notices);
    parse_trimmed_string_allow_empty(obj, "notes_model", &mut cfg.notes_model, &mut notices);
    parse_extra_map(obj, "notes_extra", &mut cfg.notes_extra, &mut notices);
    parse_u64_min(
        obj,
        "notes_interval_s",
        MIN_NOTES_INTERVAL_S,
        &mut cfg.notes_interval_s,
        &mut notices,
    );
    parse_bool(
        obj,
        "notes_auto_summary",
        &mut cfg.notes_auto_summary,
        &mut notices,
    );
    parse_notes_export(obj, &mut cfg.notes_export, &mut notices);
    parse_bool(obj, "notes_review", &mut cfg.notes_review, &mut notices);
    parse_u64_clamped(
        obj,
        "review_poll_s",
        MIN_REVIEW_POLL_S,
        MAX_REVIEW_POLL_S,
        &mut cfg.review_poll_s,
        &mut notices,
    );
    parse_trimmed_string_allow_empty(obj, "context_hint", &mut cfg.context_hint, &mut notices);
    parse_trimmed_string_allow_empty(obj, "context_vault", &mut cfg.context_vault, &mut notices);
    parse_bool(
        obj,
        "speaker_diarization",
        &mut cfg.speaker_diarization,
        &mut notices,
    );
    parse_bool(
        obj,
        "soniox_native_translate",
        &mut cfg.soniox_native_translate,
        &mut notices,
    );

    ConfigLoadResult {
        config: cfg,
        notices,
    }
}

/// Atomically updates top-level keys (or `prices.<model>` nested keys) inside
/// `<data_dir>/config.json` while preserving all unknown keys (4.3 F-1, F-2).
///
/// - Creates `config.json` (and `data_dir`) if it does not exist.
/// - Refuses to overwrite and returns an error if an existing `config.json` is malformed JSON
///   or not a JSON object.
/// - Writes to a temporary file, calls `sync_all`, and atomically renames into place.
pub fn update_config_keys(data_dir: &Path, updates: &[(&str, Value)]) -> Result<(), StoreError> {
    let final_path = data_dir.join("config.json");

    let mut map = match fs::read_to_string(&final_path) {
        Ok(raw) => {
            match serde_json::from_str::<Value>(raw.strip_prefix('\u{feff}').unwrap_or(&raw))? {
                Value::Object(obj) => obj,
                _ => {
                    return Err(StoreError::Io {
                        path: final_path,
                        source: io::Error::new(
                            ErrorKind::InvalidData,
                            "config.json root must be a JSON object",
                        ),
                    });
                }
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Map::new(),
        Err(source) => {
            return Err(StoreError::Io {
                path: final_path,
                source,
            });
        }
    };

    for (key, value) in updates {
        if let Some(model) = key.strip_prefix("prices.") {
            let prices_entry = map
                .entry("prices".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !prices_entry.is_object() {
                *prices_entry = Value::Object(Map::new());
            }
            if let Some(prices_map) = prices_entry.as_object_mut() {
                prices_map.insert(model.to_string(), value.clone());
            }
        } else {
            map.insert((*key).to_string(), value.clone());
        }
    }

    fs::create_dir_all(data_dir).map_err(|source| StoreError::Io {
        path: data_dir.to_path_buf(),
        source,
    })?;

    let serialized = serde_json::to_string_pretty(&Value::Object(map))?;
    let seq = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = data_dir.join(format!("config.json.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> io::Result<()> {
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

fn push_field_notice(notices: &mut Vec<String>, key: &str, expected: &str) {
    log::warn!("config.json key '{key}' has invalid value (expected {expected}); using default");
    notices.push(format!(
        "Invalid '{key}' value in config.json (expected {expected}); using default."
    ));
}

fn parse_string(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut String,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(s) = val.as_str() {
            *target = s.to_string();
        } else {
            push_field_notice(notices, key, "a string");
        }
    }
}

fn parse_trimmed_string_allow_empty(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut String,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(s) = val.as_str() {
            *target = s.trim().to_string();
        } else {
            push_field_notice(notices, key, "a string");
        }
    }
}

fn parse_u64_min(
    obj: &Map<String, Value>,
    key: &str,
    min: u64,
    target: &mut u64,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64() {
            *target = n.max(min);
        } else {
            push_field_notice(notices, key, "an integer ≥ 0");
        }
    }
}

fn parse_u64_clamped(
    obj: &Map<String, Value>,
    key: &str,
    min: u64,
    max: u64,
    target: &mut u64,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64() {
            *target = n.clamp(min, max);
        } else {
            push_field_notice(notices, key, "an integer ≥ 0");
        }
    }
}

fn parse_notes_export(
    obj: &Map<String, Value>,
    target: &mut NotesExport,
    notices: &mut Vec<String>,
) {
    let Some(val) = obj.get("notes_export") else {
        return;
    };
    if val.is_object() {
        if let Ok(parsed) = serde_json::from_value::<NotesExport>(val.clone()) {
            *target = parsed;
            return;
        }
    }
    *target = NotesExport::Off;
    push_field_notice(notices, "notes_export", "a valid notes export object");
}

fn parse_non_empty_string(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut String,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                *target = trimmed.to_string();
                return;
            }
        }
        push_field_notice(notices, key, "a non-empty string");
    }
}

fn parse_bool(obj: &Map<String, Value>, key: &str, target: &mut bool, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(b) = val.as_bool() {
            *target = b;
        } else {
            push_field_notice(notices, key, "a boolean");
        }
    }
}

fn parse_u64(obj: &Map<String, Value>, key: &str, target: &mut u64, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64() {
            *target = n;
        } else {
            push_field_notice(notices, key, "an integer ≥ 0");
        }
    }
}

fn parse_u32(obj: &Map<String, Value>, key: &str, target: &mut u32, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64().and_then(|v| u32::try_from(v).ok()) {
            *target = n;
        } else {
            push_field_notice(notices, key, "a 32-bit integer ≥ 0");
        }
    }
}

fn parse_usize(obj: &Map<String, Value>, key: &str, target: &mut usize, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64().and_then(|v| usize::try_from(v).ok()) {
            *target = n;
        } else {
            push_field_notice(notices, key, "an integer ≥ 0");
        }
    }
}

fn parse_optional_non_negative_f64(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut Option<f64>,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if val.is_null() {
            *target = None;
        } else if let Some(n) = val.as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
            *target = Some(n);
        } else {
            push_field_notice(notices, key, "a number ≥ 0 or null");
        }
    }
}

fn parse_extra_map(
    obj: &Map<String, Value>,
    key: &str,
    target: &mut BTreeMap<String, Value>,
    notices: &mut Vec<String>,
) {
    if let Some(val) = obj.get(key) {
        if let Some(map) = val.as_object() {
            *target = map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        } else {
            push_field_notice(notices, key, "a JSON object");
        }
    }
}

fn parse_prices(obj: &Map<String, Value>, target: &mut PriceTable, notices: &mut Vec<String>) {
    let Some(val) = obj.get("prices") else {
        return;
    };
    let Some(map) = val.as_object() else {
        push_field_notice(notices, "prices", "an object of per-model prices");
        return;
    };

    for (model, entry) in map {
        match serde_json::from_value::<Price>(entry.clone()) {
            Ok(price)
                if price.input.is_finite()
                    && price.input >= 0.0
                    && price.cached_input.is_finite()
                    && price.cached_input >= 0.0
                    && price.output.is_finite()
                    && price.output >= 0.0 =>
            {
                target.insert(model.clone(), price);
            }
            _ => {
                log::warn!("config.json prices entry for model '{model}' is invalid; skipped");
                notices.push(format!(
                    "Invalid 'prices.{model}' price format in config.json; ignored."
                ));
            }
        }
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn backend_roundtrip_preserves_other_keys() {
        let tmp = std::env::temp_dir().join(format!("rtt-coach-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        for backend in [
            json!({"kind":"cli-session","agent":"pi","session_id":"abc","session_path":"example.jsonl","cwd":"project","label":"project","tool_mode":"read-only"}),
            json!({"kind":"api"}),
        ] {
            update_config_keys(
                &tmp,
                &[
                    ("reply_model", json!("local")),
                    ("reply_backend", backend.clone()),
                ],
            )
            .unwrap();
            let loaded = load_config(&tmp);
            assert!(loaded.notices.is_empty());
            assert_eq!(loaded.config.reply_model, "local");
            assert_eq!(
                serde_json::to_value(loaded.config.reply_backend).unwrap(),
                backend
            );
        }
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn bad_reply_backend_falls_back_with_one_field_notice() {
        for value in [
            json!(null),
            json!({"kind":"other"}),
            json!({"kind":"cli-session","agent":"pi","session_id":"abc"}),
            json!({"kind":"cli-session","agent":"codex","session_id":"abc","tool_mode":"no-tools"}),
            json!({"kind":"cli-session","agent":"claude","session_id":" "}),
            json!({"kind":"cli-session","agent":"opencode","session_id":"last"}),
        ] {
            let loaded =
                parse_config_str(&json!({"reply_backend":value,"reply_model":"ok"}).to_string());
            assert_eq!(loaded.config.reply_backend, ReplyBackend::Api);
            assert_eq!(loaded.config.reply_model, "ok");
            assert_eq!(loaded.notices.len(), 1);
            assert!(loaded.notices[0].contains("reply_backend"));
        }
    }
}

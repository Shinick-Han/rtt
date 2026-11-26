//! Resilient configuration loader for `config.json` (implementation plan section 6.7).

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use rtt_core::{Config, Price, PriceTable, Provider};
use serde_json::{Map, Value};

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
                notices: vec![format!(
                    "config.json 읽기 실패로 기본값을 사용합니다: {err}"
                )],
            }
        }
    }
}

/// Parses a JSON string into [`ConfigLoadResult`], validating each known field independently.
///
/// Unknown keys are ignored. Fields with wrong types or invalid values fall back to their
/// defaults and append a notice.
#[must_use]
pub fn parse_config_str(raw: &str) -> ConfigLoadResult {
    let mut notices = Vec::new();
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(err) => {
            log::warn!("config.json parse error: {err}");
            notices.push(format!(
                "config.json 파싱 실패로 기본값을 사용합니다: {err}"
            ));
            return ConfigLoadResult {
                config: Config::default(),
                notices,
            };
        }
    };

    let Some(obj) = value.as_object() else {
        log::warn!("config.json root is not a JSON object");
        notices.push("config.json 루트가 JSON 객체가 아니어서 기본값을 사용합니다.".to_string());
        return ConfigLoadResult {
            config: Config::default(),
            notices,
        };
    };

    let mut cfg = Config::default();

    parse_non_empty_string(obj, "api_base", &mut cfg.api_base, &mut notices);
    if let Some(val) = obj.get("provider") {
        if let Some(provider) = val.as_str().and_then(Provider::from_code) {
            cfg.provider = provider;
        } else {
            push_field_notice(&mut notices, "provider", "지원 공급자 코드");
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

    ConfigLoadResult {
        config: cfg,
        notices,
    }
}

fn push_field_notice(notices: &mut Vec<String>, key: &str, expected: &str) {
    log::warn!("config.json key '{key}' has invalid value (expected {expected}); using default");
    notices.push(format!(
        "config.json의 '{key}' 값이 올바르지 않아 기본값을 사용합니다({expected} 필요)."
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
            push_field_notice(notices, key, "문자열");
        }
    }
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
        push_field_notice(notices, key, "비어 있지 않은 문자열");
    }
}

fn parse_bool(obj: &Map<String, Value>, key: &str, target: &mut bool, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(b) = val.as_bool() {
            *target = b;
        } else {
            push_field_notice(notices, key, "불리언");
        }
    }
}

fn parse_u64(obj: &Map<String, Value>, key: &str, target: &mut u64, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64() {
            *target = n;
        } else {
            push_field_notice(notices, key, "0 이상의 정수");
        }
    }
}

fn parse_u32(obj: &Map<String, Value>, key: &str, target: &mut u32, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64().and_then(|v| u32::try_from(v).ok()) {
            *target = n;
        } else {
            push_field_notice(notices, key, "0 이상의 32비트 정수");
        }
    }
}

fn parse_usize(obj: &Map<String, Value>, key: &str, target: &mut usize, notices: &mut Vec<String>) {
    if let Some(val) = obj.get(key) {
        if let Some(n) = val.as_u64().and_then(|v| usize::try_from(v).ok()) {
            *target = n;
        } else {
            push_field_notice(notices, key, "0 이상의 정수");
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
            push_field_notice(notices, key, "0 이상의 숫자 또는 null");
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
            push_field_notice(notices, key, "JSON 객체");
        }
    }
}

fn parse_prices(obj: &Map<String, Value>, target: &mut PriceTable, notices: &mut Vec<String>) {
    let Some(val) = obj.get("prices") else {
        return;
    };
    let Some(map) = val.as_object() else {
        push_field_notice(notices, "prices", "모델별 단가 객체");
        return;
    };

    let mut table = PriceTable::new();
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
                table.insert(model.clone(), price);
            }
            _ => {
                log::warn!("config.json prices entry for model '{model}' is invalid; skipped");
                notices.push(format!(
                    "config.json의 'prices.{model}' 단가 형식이 올바르지 않아 무시합니다."
                ));
            }
        }
    }
    *target = table;
}

//! Application configuration schema and defaults (section 6.7).
//!
//! Disk loading and resilient field-by-field validation live in `rtt-store` (W4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{PriceTable, Provider};

/// Application configuration loaded from `%LOCALAPPDATA%\RTT\config.json`.
///
/// All fields are optional in JSON and fall back to their documented defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Active LLM API provider. Default [`Provider::OpenAi`].
    pub provider: Provider,
    /// Base URL for the OpenAI-compatible API endpoint (used when `provider == Provider::Custom`).
    pub api_base: String,
    /// Model name used for sentence translation.
    pub translate_model: String,
    /// Extra JSON fields merged verbatim into translation request bodies.
    pub translate_extra: BTreeMap<String, serde_json::Value>,
    /// Model name used for reply suggestion.
    pub reply_model: String,
    /// Extra JSON fields merged verbatim into reply request bodies.
    pub reply_extra: BTreeMap<String, serde_json::Value>,
    /// Per-model token prices in USD per 1M tokens.
    pub prices: PriceTable,
    /// Global hotkey chord for triggering reply suggestions.
    pub hotkey: String,
    /// Number of previously translated sentence pairs attached as translation context.
    pub context_pairs: usize,
    /// Maximum age in seconds of captions included in reply suggestion context.
    pub reply_context_seconds: u64,
    /// Maximum number of caption lines included in reply suggestion context.
    pub reply_context_lines: usize,
    /// Whether open (in-progress) sentences are also translated.
    pub partial_translation: bool,
    /// Minimum interval in milliseconds between partial translations of the same sentence.
    pub partial_interval_ms: u64,
    /// Minimum character count before an open sentence is eligible for partial translation.
    pub partial_min_chars: usize,
    /// Optional hourly spend limit in USD; exceeding it pauses partial translation.
    pub max_hourly_usd: Option<f64>,
    /// Live Captions polling interval in milliseconds.
    pub poll_interval_ms: u64,
    /// Whether to minimize and hide Live Captions from the taskbar.
    pub hide_live_captions: bool,
    /// Whether closed sentences and translations are persisted to history files.
    pub history_enabled: bool,
    /// Number of days to retain daily history files.
    pub history_retention_days: u32,
    /// Whether the RTT window stays always on top.
    pub always_on_top: bool,
}

impl Default for Config {
    fn default() -> Self {
        let mut extra = BTreeMap::new();
        extra.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String("none".to_string()),
        );

        Self {
            provider: Provider::OpenAi,
            api_base: "https://api.openai.com/v1".to_string(),
            translate_model: "gpt-5.4-mini".to_string(),
            translate_extra: extra.clone(),
            reply_model: "gpt-5.4-mini".to_string(),
            reply_extra: extra,
            prices: PriceTable::with_defaults(),
            hotkey: "ctrl+alt+r".to_string(),
            context_pairs: 3,
            reply_context_seconds: 180,
            reply_context_lines: 8,
            partial_translation: true,
            partial_interval_ms: 2000,
            partial_min_chars: 15,
            max_hourly_usd: None,
            poll_interval_ms: 50,
            hide_live_captions: true,
            history_enabled: true,
            history_retention_days: 30,
            always_on_top: true,
        }
    }
}

impl Config {
    /// Returns `provider.base_url()`, or `api_base` when `provider == Provider::Custom`.
    #[must_use]
    pub fn effective_api_base(&self) -> String {
        match self.provider.base_url() {
            Some(url) => url.to_string(),
            None => self.api_base.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Price;

    #[test]
    fn k3_effective_api_base_uses_preset_or_custom_api_base() {
        let mut cfg = Config::default();
        assert_eq!(cfg.provider, Provider::OpenAi);
        assert_eq!(cfg.effective_api_base(), "https://api.openai.com/v1");

        cfg.provider = Provider::Groq;
        cfg.api_base = "https://ignored.example.com/v1".to_string();
        assert_eq!(cfg.effective_api_base(), "https://api.groq.com/openai/v1");

        cfg.provider = Provider::Custom;
        assert_eq!(cfg.effective_api_base(), "https://ignored.example.com/v1");
    }

    #[test]
    fn config_defaults_match_section_6_7() {
        let cfg = Config::default();

        assert_eq!(cfg.api_base, "https://api.openai.com/v1");
        assert_eq!(cfg.translate_model, "gpt-5.4-mini");
        assert_eq!(
            cfg.translate_extra.get("reasoning_effort"),
            Some(&serde_json::Value::String("none".to_string()))
        );
        assert_eq!(cfg.reply_model, "gpt-5.4-mini");
        assert_eq!(
            cfg.reply_extra.get("reasoning_effort"),
            Some(&serde_json::Value::String("none".to_string()))
        );
        assert_eq!(
            cfg.prices.get("gpt-5.4-mini"),
            Some(&Price {
                input: 0.75,
                cached_input: 0.075,
                output: 4.5,
            })
        );
        assert_eq!(cfg.hotkey, "ctrl+alt+r");
        assert_eq!(cfg.context_pairs, 3);
        assert_eq!(cfg.reply_context_seconds, 180);
        assert_eq!(cfg.reply_context_lines, 8);
        assert!(cfg.partial_translation);
        assert_eq!(cfg.partial_interval_ms, 2000);
        assert_eq!(cfg.partial_min_chars, 15);
        assert_eq!(cfg.max_hourly_usd, None);
        assert_eq!(cfg.poll_interval_ms, 50);
        assert!(cfg.hide_live_captions);
        assert!(cfg.history_enabled);
        assert_eq!(cfg.history_retention_days, 30);
        assert!(cfg.always_on_top);
    }

    #[test]
    fn config_deserializes_empty_and_unknown_keys() {
        let cfg: Config = serde_json::from_str(r#"{"unknown_key": 123, "context_pairs": 5}"#)
            .expect("valid partial config");
        assert_eq!(cfg.context_pairs, 5);
        assert_eq!(cfg.translate_model, "gpt-5.4-mini");
    }
}

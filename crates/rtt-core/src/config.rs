//! Application configuration schema and defaults (section 6.7).
//!
//! Disk loading and resilient field-by-field validation live in `rtt-store` (W4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{NotesExport, NotesSettings, PriceTable, Provider, ReplyBackend};

/// Minimum allowed interval in seconds between automatic keynote updates (`notes-plan` 4.2).
pub const MIN_NOTES_INTERVAL_S: u64 = 30;

/// Default polling interval in seconds for checking pending brief reviews (`review-plan` 4.1).
pub const DEFAULT_REVIEW_POLL_S: u64 = 300;

/// Minimum allowed polling interval in seconds for brief review checks (`review-plan` 4.1).
pub const MIN_REVIEW_POLL_S: u64 = 60;

/// Maximum allowed polling interval in seconds for brief review checks (`review-plan` 4.1).
pub const MAX_REVIEW_POLL_S: u64 = 3_600;

/// Speech-to-text engine used for captions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SttBackend {
    /// Local Windows Live Captions.
    #[default]
    LiveCaptions,
    /// OpenAI Realtime Transcription.
    #[serde(rename = "openai")]
    OpenAi,
    /// Soniox Real-Time.
    Soniox,
}

impl SttBackend {
    /// Canonical configuration and CLI spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LiveCaptions => "live-captions",
            Self::OpenAi => "openai",
            Self::Soniox => "soniox",
        }
    }

    /// Parses a backend code, ignoring surrounding whitespace and ASCII case.
    pub fn parse(raw: &str) -> Option<Self> {
        let code = raw.trim();
        [Self::LiveCaptions, Self::OpenAi, Self::Soniox]
            .into_iter()
            .find(|backend| code.eq_ignore_ascii_case(backend.as_str()))
    }

    /// Display name for the caption engine.
    pub const fn label(self) -> &'static str {
        match self {
            Self::LiveCaptions => "Live Captions",
            Self::OpenAi => "OpenAI Realtime",
            Self::Soniox => "Soniox",
        }
    }

    /// Next engine in settings order, wrapping after Soniox.
    pub const fn next(self) -> Self {
        match self {
            Self::LiveCaptions => Self::OpenAi,
            Self::OpenAi => Self::Soniox,
            Self::Soniox => Self::LiveCaptions,
        }
    }

    /// Whether this engine consumes streaming audio.
    pub const fn is_streaming(self) -> bool {
        !matches!(self, Self::LiveCaptions)
    }
}

const fn default_true() -> bool {
    true
}

/// Application configuration loaded from `%LOCALAPPDATA%\RTT\config.json`.
///
/// All fields are optional in JSON and fall back to their documented defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Speech-to-text caption engine.
    #[serde(default)]
    pub stt_backend: SttBackend,
    /// Streaming model override. Empty selects the backend default.
    #[serde(default)]
    pub stt_model: String,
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
    /// Active reply coach, independent of the API model.
    #[serde(default)]
    pub reply_backend: ReplyBackend,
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
    /// Whether automatic live keynotes are enabled.
    pub notes_enabled: bool,
    /// Model name used for notes and summaries (`""` means same as `translate_model`).
    pub notes_model: String,
    /// Extra JSON fields merged into notes requests when `notes_model` is non-empty.
    pub notes_extra: BTreeMap<String, serde_json::Value>,
    /// Minimum interval in seconds between automatic keynote updates (clamped to at least 30).
    pub notes_interval_s: u64,
    /// Whether clearing the live view triggers an automatic summary when eligible.
    pub notes_auto_summary: bool,
    /// Export destination for newly started notes.
    pub notes_export: NotesExport,
    /// Whether automatic meeting brief generation and review workflow are enabled (`review-plan` 4.1).
    pub notes_review: bool,
    /// Polling interval in seconds for checking pending brief reviews (60..=3600, `review-plan` 4.1).
    pub review_poll_s: u64,
    /// Session topic or domain hint added to translation, reply, and Say prompts (`""` = none).
    pub context_hint: String,
    /// Obsidian vault queried for prompt context (`""` = reuse the Obsidian notes export vault,
    /// `"off"` = disabled; `m2-obsidian-rag-plan` M2-C1).
    pub context_vault: String,
    /// Whether other-side speakers are separated by voice (M3). Default `true`.
    pub speaker_diarization: bool,
    /// Whether Soniox translates captions itself instead of the LLM provider. Default `true`.
    #[serde(default = "default_true")]
    pub soniox_native_translate: bool,
}

impl Default for Config {
    fn default() -> Self {
        let mut extra = BTreeMap::new();
        extra.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String("none".to_string()),
        );

        Self {
            stt_backend: SttBackend::default(),
            stt_model: String::new(),
            provider: Provider::OpenAi,
            api_base: "https://api.openai.com/v1".to_string(),
            translate_model: "gpt-5.4-mini".to_string(),
            translate_extra: extra.clone(),
            reply_backend: ReplyBackend::Api,
            reply_model: "gpt-5.4-mini".to_string(),
            reply_extra: extra.clone(),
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
            notes_enabled: true,
            notes_model: String::new(),
            notes_extra: extra,
            notes_interval_s: 120,
            notes_auto_summary: true,
            notes_export: NotesExport::Off,
            notes_review: true,
            review_poll_s: DEFAULT_REVIEW_POLL_S,
            context_hint: String::new(),
            context_vault: String::new(),
            speaker_diarization: true,
            soniox_native_translate: true,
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

    /// Returns the effective notes model and its extra request body fields (`notes-plan` 4.2).
    ///
    /// When `notes_model` is empty (or whitespace-only), falls back to `translate_model`
    /// and `translate_extra`.
    #[must_use]
    pub fn effective_notes_model(&self) -> (&str, &BTreeMap<String, serde_json::Value>) {
        let trimmed = self.notes_model.trim();
        if trimmed.is_empty() {
            (&self.translate_model, &self.translate_extra)
        } else {
            (trimmed, &self.notes_extra)
        }
    }

    /// Extracts the hot-swappable [`NotesSettings`] snapshot from this configuration.
    #[must_use]
    pub fn notes_settings(&self) -> NotesSettings {
        NotesSettings {
            enabled: self.notes_enabled,
            auto_summary: self.notes_auto_summary,
            export: self.notes_export.clone(),
            review: self.notes_review,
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
        assert!(cfg.notes_enabled);
        assert_eq!(cfg.notes_model, "");
        assert_eq!(
            cfg.notes_extra.get("reasoning_effort"),
            Some(&serde_json::Value::String("none".to_string()))
        );
        assert_eq!(cfg.notes_interval_s, 120);
        assert!(cfg.notes_auto_summary);
        assert_eq!(cfg.notes_export, NotesExport::Off);
        assert!(cfg.notes_review);
        assert_eq!(cfg.review_poll_s, DEFAULT_REVIEW_POLL_S);
        assert_eq!(cfg.context_hint, "");
        assert_eq!(cfg.context_vault, "");
        assert!(cfg.speaker_diarization);
        assert!(cfg.soniox_native_translate);
    }

    #[test]
    fn nt1_effective_notes_model_and_notes_settings() {
        let mut cfg = Config {
            translate_model: "gpt-6-luna".to_string(),
            ..Config::default()
        };
        cfg.translate_extra.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String("low".to_string()),
        );
        cfg.notes_extra.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String("none".to_string()),
        );

        // Empty (or whitespace) notes_model falls back to translate_model and translate_extra.
        let (model, extra) = cfg.effective_notes_model();
        assert_eq!(model, "gpt-6-luna");
        assert_eq!(
            extra.get("reasoning_effort"),
            Some(&serde_json::Value::String("low".to_string()))
        );

        cfg.notes_model = "   ".to_string();
        assert_eq!(cfg.effective_notes_model().0, "gpt-6-luna");

        // Explicit notes_model uses notes_model and notes_extra.
        cfg.notes_model = "gpt-5.4-mini".to_string();
        let (model, extra) = cfg.effective_notes_model();
        assert_eq!(model, "gpt-5.4-mini");
        assert_eq!(
            extra.get("reasoning_effort"),
            Some(&serde_json::Value::String("none".to_string()))
        );

        let dest = NotesExport::Notion {
            parent: "page-1".to_string(),
            parent_title: "Notes".to_string(),
            review_db: None,
            review_db_title: None,
        };
        cfg.notes_enabled = false;
        cfg.notes_auto_summary = false;
        cfg.notes_review = false;
        cfg.notes_export = dest.clone();
        assert_eq!(
            cfg.notes_settings(),
            NotesSettings {
                enabled: false,
                auto_summary: false,
                export: dest,
                review: false,
            }
        );
    }

    #[test]
    fn config_deserializes_empty_and_unknown_keys() {
        let cfg: Config = serde_json::from_str(r#"{"unknown_key": 123, "context_pairs": 5}"#)
            .expect("valid partial config");
        assert_eq!(cfg.context_pairs, 5);
        assert_eq!(cfg.translate_model, "gpt-5.4-mini");
        assert_eq!(cfg.context_hint, "");
    }

    #[test]
    fn m1_t1_context_hint_roundtrips() {
        let cfg = Config {
            context_hint: "RTT release planning".to_string(),
            ..Config::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains(r#""context_hint":"RTT release planning""#));
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), cfg);
    }

    #[test]
    fn m2_t1_context_vault_defaults_empty_and_roundtrips() {
        let legacy: Config = serde_json::from_str(r#"{"context_hint": "Planning"}"#).unwrap();
        assert_eq!(legacy.context_vault, "");

        let cfg = Config {
            context_vault: "Agent-Knowledge".to_string(),
            ..Config::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains(r#""context_vault":"Agent-Knowledge""#));
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), cfg);
    }
}

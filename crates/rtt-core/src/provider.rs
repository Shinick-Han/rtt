//! LLM provider presets, key provenance, redacted secrets, model metadata,
//! and dynamic LLM availability contracts (`onboard-plan` section 3.1).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Price;

/// LLM API provider. Serializes and deserializes as [`Provider::code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Provider {
    /// OpenAI (`openai`).
    #[default]
    #[serde(rename = "openai")]
    OpenAi,
    /// Google Gemini (`gemini`).
    #[serde(rename = "gemini")]
    Gemini,
    /// Anthropic (`anthropic`).
    #[serde(rename = "anthropic")]
    Anthropic,
    /// OpenRouter (`openrouter`).
    #[serde(rename = "openrouter")]
    OpenRouter,
    /// Groq (`groq`).
    #[serde(rename = "groq")]
    Groq,
    /// NVIDIA (`nvidia`).
    #[serde(rename = "nvidia")]
    Nvidia,
    /// User-specified OpenAI-compatible endpoint (`custom`).
    #[serde(rename = "custom")]
    Custom,
}

impl Provider {
    /// Preset providers excluding [`Provider::Custom`], in canonical UI order.
    pub const PRESETS: [Provider; 6] = [
        Self::OpenAi,
        Self::Gemini,
        Self::Anthropic,
        Self::OpenRouter,
        Self::Groq,
        Self::Nvidia,
    ];

    /// Canonical lowercase provider code matching serde representation.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::Anthropic => "anthropic",
            Self::OpenRouter => "openrouter",
            Self::Groq => "groq",
            Self::Nvidia => "nvidia",
            Self::Custom => "custom",
        }
    }

    /// Parses a provider code case-insensitively.
    #[must_use]
    pub fn from_code(s: &str) -> Option<Provider> {
        let trimmed = s.trim();
        [
            Self::OpenAi,
            Self::Gemini,
            Self::Anthropic,
            Self::OpenRouter,
            Self::Groq,
            Self::Nvidia,
            Self::Custom,
        ]
        .into_iter()
        .find(|provider| provider.code().eq_ignore_ascii_case(trimmed))
    }

    /// User-facing provider label displayed in the terminal UI.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Gemini => "Google Gemini",
            Self::Anthropic => "Anthropic",
            Self::OpenRouter => "OpenRouter",
            Self::Groq => "Groq",
            Self::Nvidia => "NVIDIA",
            Self::Custom => "Custom",
        }
    }

    /// Default OpenAI-compatible API base URL without trailing `'/'`.
    /// Returns `None` for [`Provider::Custom`].
    #[must_use]
    pub const fn base_url(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com/v1beta/openai"),
            Self::Anthropic => Some("https://api.anthropic.com/v1"),
            Self::OpenRouter => Some("https://openrouter.ai/api/v1"),
            Self::Groq => Some("https://api.groq.com/openai/v1"),
            Self::Nvidia => Some("https://integrate.api.nvidia.com/v1"),
            Self::Custom => None,
        }
    }

    /// Web page URL where a user can issue or manage API keys for this provider.
    #[must_use]
    pub const fn key_page(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://platform.openai.com/api-keys"),
            Self::Gemini => Some("https://aistudio.google.com/apikey"),
            Self::Anthropic => Some("https://platform.claude.com/settings/keys"),
            Self::OpenRouter => Some("https://openrouter.ai/keys"),
            Self::Groq => Some("https://console.groq.com/keys"),
            Self::Nvidia => Some("https://build.nvidia.com"),
            Self::Custom => None,
        }
    }

    /// Guesses the provider from the key prefix. Never contacts any server.
    ///
    /// Prefix precedence: `sk-ant-` -> `sk-or-` -> `gsk_` -> `AIza` -> `nvapi-` -> `sk-`.
    #[must_use]
    pub fn detect(key: &str) -> Option<Provider> {
        let trimmed = key.trim();
        if trimmed.starts_with("sk-ant-") {
            Some(Self::Anthropic)
        } else if trimmed.starts_with("sk-or-") {
            Some(Self::OpenRouter)
        } else if trimmed.starts_with("gsk_") {
            Some(Self::Groq)
        } else if trimmed.starts_with("AIza") {
            Some(Self::Gemini)
        } else if trimmed.starts_with("nvapi-") {
            Some(Self::Nvidia)
        } else if trimmed.starts_with("sk-") {
            Some(Self::OpenAi)
        } else {
            None
        }
    }
}

/// Where the active API key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyOrigin {
    /// Stored in the persistent key store (Windows Credential Manager).
    Stored,
    /// Resolved from the `OPENAI_API_KEY` environment variable.
    EnvVar,
}

/// Secret text (such as a pasted API key) that must never be printed, logged, or serialized.
///
/// Intentionally omits `Display`, `Serialize`, and `Deserialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(String);

impl SecretText {
    /// Trims surrounding whitespace and returns `None` if the result is empty.
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Option<Self> {
        let trimmed = raw.into().trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(Self(trimmed))
        }
    }

    /// Exposes the underlying secret string for controlled internal use only.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Returns the last 4 characters, or `"****"` if the secret has fewer than 8 characters.
    #[must_use]
    pub fn last4(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() < 8 {
            "****".to_string()
        } else {
            chars[chars.len() - 4..].iter().collect()
        }
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText([REDACTED])")
    }
}

/// Model capability classification used when listing provider models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelKind {
    /// Chat / text completion model usable for translation and reply suggestions.
    Chat,
    /// Speech / audio recognition or synthesis model.
    Speech,
    /// Embeddings, image/video generation, moderation, or other non-chat models.
    Other,
}

/// Purpose for which a model is being selected or probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelPurpose {
    /// Real-time sentence translation.
    Translate,
    /// Conversational reply suggestion.
    Reply,
    /// Live keynotes and meeting summaries.
    Notes,
}

/// Metadata for a single model returned by a provider catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Provider model identifier.
    pub id: String,
    /// Coarse capability classification.
    pub kind: ModelKind,
    /// USD per 1M tokens when reported by the provider (OpenRouter) or present in the built-in table.
    pub price: Option<Price>,
    /// Pre-selected default for this provider (section 4.2 C-3). At most one per list.
    pub suggested: bool,
}

/// Whether translation/reply calls can be made right now. Read on every request.
pub trait LlmAvailability: Send + Sync {
    /// Returns `true` when an active API key/client is currently available.
    fn available(&self) -> bool;

    /// Snapshots the active backend for the next reply.
    fn active_reply_backend(&self) -> crate::ReplyBackend {
        crate::ReplyBackend::Api
    }
}

/// Fixed [`LlmAvailability`] for tests and static configurations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedAvailability(pub bool);

impl LlmAvailability for FixedAvailability {
    fn available(&self) -> bool {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k1_provider_roundtrip_presets_and_detect() {
        assert_eq!(Provider::PRESETS.len(), 6);
        assert!(!Provider::PRESETS.contains(&Provider::Custom));

        let all = [
            Provider::OpenAi,
            Provider::Gemini,
            Provider::Anthropic,
            Provider::OpenRouter,
            Provider::Groq,
            Provider::Nvidia,
            Provider::Custom,
        ];

        for p in all {
            let code = p.code();
            assert_eq!(Provider::from_code(code), Some(p));
            assert_eq!(Provider::from_code(&code.to_ascii_uppercase()), Some(p));

            let json = serde_json::to_string(&p).unwrap();
            assert_eq!(json, format!("\"{code}\""));
            assert_eq!(serde_json::from_str::<Provider>(&json).unwrap(), p);
            assert!(!p.label().is_empty());

            if p == Provider::Custom {
                assert_eq!(p.base_url(), None);
                assert_eq!(p.key_page(), None);
            } else {
                let url = p.base_url().expect("preset base_url");
                assert!(url.starts_with("https://"));
                assert!(!url.ends_with('/'));
                assert!(p
                    .key_page()
                    .expect("preset key_page")
                    .starts_with("https://"));
            }
        }

        assert_eq!(Provider::from_code("unknown"), None);

        assert_eq!(
            Provider::detect("sk-ant-api03-abcdef1234"),
            Some(Provider::Anthropic)
        );
        assert_eq!(
            Provider::detect("sk-or-v1-abcdef1234"),
            Some(Provider::OpenRouter)
        );
        assert_eq!(Provider::detect("gsk_abcdef123456"), Some(Provider::Groq));
        assert_eq!(
            Provider::detect("AIzaSyDummyKey1234"),
            Some(Provider::Gemini)
        );
        assert_eq!(
            Provider::detect("nvapi-abcdef123456"),
            Some(Provider::Nvidia)
        );
        assert_eq!(
            Provider::detect("sk-proj-abcdef1234"),
            Some(Provider::OpenAi)
        );
        assert_eq!(
            Provider::detect("  sk-ant-trimmed  "),
            Some(Provider::Anthropic)
        );
        assert_eq!(Provider::detect("xyz"), None);
        assert_eq!(Provider::detect(""), None);
    }

    #[test]
    fn k2_secret_text_debug_redacts_and_last4_masks_short() {
        assert_eq!(SecretText::new(""), None);
        assert_eq!(SecretText::new("   \t\r\n "), None);

        let secret = SecretText::new("  sk-proj-supersecret-f2a9  ").expect("non-empty secret");
        assert_eq!(secret.expose(), "sk-proj-supersecret-f2a9");
        assert_eq!(secret.last4(), "f2a9");

        let dbg = format!("{secret:?}");
        assert_eq!(dbg, "SecretText([REDACTED])");
        assert!(!dbg.contains("supersecret"));
        assert!(!dbg.contains("f2a9"));

        let short = SecretText::new("1234567").expect("7 chars");
        assert_eq!(short.last4(), "****");

        let exact8 = SecretText::new("12345678").expect("8 chars");
        assert_eq!(exact8.last4(), "5678");
    }

    #[test]
    fn fixed_availability_implements_llm_availability() {
        let on: Box<dyn LlmAvailability> = Box::new(FixedAvailability(true));
        let off: Box<dyn LlmAvailability> = Box::new(FixedAvailability(false));
        assert!(on.available());
        assert!(!off.available());
    }
}

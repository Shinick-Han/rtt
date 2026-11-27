//! Model listing, capability classification, default selection, and probe ladder
//! (`onboard-plan` sections 3.2 and 4.2 C-1..C-7).

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

use rtt_core::{Lang, ModelInfo, ModelKind, ModelPurpose, Price, PriceTable, Provider};
use serde::Deserialize;
use serde_json::{Map, Value};
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::client::DEFAULT_CONNECT_TIMEOUT;
use crate::key::{sanitize_message, ApiKey};
use crate::parse::{clean_translation, TRANSLATE_MARKER};
use crate::prompts::{reply_system_prompt, translate_system_prompt};
use crate::transport::{build_agent, ActiveCalls};

/// Fixed probe sentence required by C-4 (never uses user data).
pub const PROBE_SENTENCE: &str = "Hello, can you hear me?";

/// Anthropic API version header verified against official Models API docs
/// (`https://platform.claude.com/docs/en/api/models/list`).
pub const ANTHROPIC_VERSION_HEADER: &str = "2023-06-01";

/// Public OpenRouter models catalog URL queried without credentials for model pricing (`price-plan` P-2).
pub const PUBLIC_PRICE_CATALOG_URL: &str = "https://openrouter.ai/api/v1/models";

const LIST_TIMEOUT: Duration = Duration::from_secs(15);
const PROBE_TRANSLATE_TIMEOUT: Duration = Duration::from_secs(20);
const PROBE_REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CATALOG_BODY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROBE_BODY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ERROR_BODY_BYTES: u64 = 64 * 1024;
const MAX_ERROR_CHARS: usize = 300;

const SPEECH_KEYWORDS: &[&str] = &[
    "whisper",
    "transcribe",
    "realtime",
    "audio",
    "tts",
    "speech",
    "orpheus",
    "live",
];

const OTHER_KEYWORDS: &[&str] = &[
    "embed",
    "moderation",
    "image",
    "dall-e",
    "imagen",
    "veo",
    "sora",
    "guard",
    "safety",
    "rerank",
    "retriev",
    "clip",
    "search",
    "codex",
    "computer-use",
    "deep-research",
    "starcoder",
    "detector",
    "pii",
    "calibration",
];

const SUGGESTED_KEYWORDS: &[&str] = &[
    "flash-lite",
    "flash",
    "haiku",
    "mini",
    "nano",
    "instant",
    "8b",
    "20b",
];

/// Categorized model catalog returned by [`list_models`].
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCatalog {
    /// Chat models usable for translation and reply suggestions.
    pub chat: Vec<ModelInfo>,
    /// Speech/audio models (counted for future multilingual phase).
    pub speech: Vec<ModelInfo>,
    /// Count of filtered non-chat, non-speech models.
    pub other_count: usize,
}

/// Successful result of [`probe_model`].
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// End-to-end latency in milliseconds of the winning probe request.
    pub latency_ms: u64,
    /// Extra request body fields (e.g. `reasoning_effort`) that succeeded on the probe ladder.
    pub extra: BTreeMap<String, Value>,
}

/// Categorized user-facing errors for model listing and probing (C-6).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogError {
    /// HTTP 401 unauthorized / invalid key.
    #[error("Invalid API key.")]
    BadKey,
    /// HTTP 403 forbidden / model permission denied.
    #[error("{0}")]
    Denied(String),
    /// HTTP 429 rate limit or quota/balance exceeded.
    #[error("{0}")]
    Limited(String),
    /// HTTP 404 model not found.
    #[error("{0}")]
    NotFound(String),
    /// Network or connection error.
    #[error("{0}")]
    Network(String),
    /// Other HTTP or parsing error, sanitized and truncated to <= 300 chars.
    #[error("{0}")]
    Other(String),
}

/// Validates and normalizes an API base URL per C-7.
///
/// Allows `https://` URLs with a non-empty host, plus `http://localhost` and `http://127.0.0.1`
/// for local OpenAI-compatible servers and offline tests. Strips any trailing `'/'`.
pub fn validate_base_url(base: &str) -> Result<String, CatalogError> {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(CatalogError::Other("API URL is empty.".to_string()));
    }

    if let Some(rest) = trimmed.strip_prefix("https://") {
        let host = rest.split('/').next().unwrap_or("");
        if !host.is_empty() && !host.starts_with(':') {
            return Ok(trimmed.to_string());
        }
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        let is_localhost = rest
            .strip_prefix("localhost")
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(':') || tail.starts_with('/'));
        let is_loopback = rest
            .strip_prefix("127.0.0.1")
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(':') || tail.starts_with('/'));
        if is_localhost || is_loopback {
            return Ok(trimmed.to_string());
        }
    }

    Err(CatalogError::Other(
        "API URL must start with https:// (or http://localhost or http://127.0.0.1).".to_string(),
    ))
}

/// Lists models available for `key` at `provider`/`base` (4.2 C-1..C-3, C-6, C-7).
pub fn list_models(
    provider: Provider,
    base: &str,
    key: &ApiKey,
) -> Result<ModelCatalog, CatalogError> {
    let base = validate_base_url(base)?;
    let agent = build_agent(ActiveCalls::default(), DEFAULT_CONNECT_TIMEOUT);

    match provider {
        Provider::Anthropic => list_anthropic(&agent, &base, key),
        Provider::OpenRouter => list_openrouter(&agent, &base, key),
        Provider::OpenAi
        | Provider::Gemini
        | Provider::Groq
        | Provider::Nvidia
        | Provider::Custom => list_openai_compat(&agent, provider, &base, key),
    }
}

/// Returns `true` for providers that use the public OpenRouter price catalog (`price-plan` P-3, P-4).
#[must_use]
pub const fn supports_public_prices(provider: Provider) -> bool {
    matches!(
        provider,
        Provider::OpenAi | Provider::Gemini | Provider::Anthropic
    )
}

/// Maps a provider model ID to its exact key in the public OpenRouter price catalog (`price-plan` P-3).
///
/// Returns `None` for providers that do not use the public catalog (OpenRouter, Groq, NVIDIA,
/// Custom), for empty IDs, and for variant IDs containing `':'` (such as `:batch`).
#[must_use]
pub fn public_price_key(provider: Provider, model_id: &str) -> Option<String> {
    let trimmed = model_id.trim();
    if trimmed.is_empty() || trimmed.contains(':') {
        return None;
    }

    match provider {
        Provider::OpenAi => Some(format!("openai/{trimmed}")),
        Provider::Gemini => {
            let stripped = trimmed.strip_prefix("models/").unwrap_or(trimmed);
            if stripped.is_empty() {
                return None;
            }
            Some(format!("google/{stripped}"))
        }
        Provider::Anthropic => {
            let without_date = strip_compact_date_suffix(trimmed).unwrap_or(trimmed);
            if without_date.is_empty() {
                return None;
            }
            let dotted = replace_digit_hyphens_with_dots(without_date);
            Some(format!("anthropic/{dotted}"))
        }
        Provider::OpenRouter | Provider::Groq | Provider::Nvidia | Provider::Custom => None,
    }
}

/// Looks up a model's price in a fetched public OpenRouter [`PriceTable`] using [`public_price_key`].
#[must_use]
pub fn lookup_public_price(
    public_prices: &PriceTable,
    provider: Provider,
    model_id: &str,
) -> Option<Price> {
    let key = public_price_key(provider, model_id)?;
    public_prices.get(&key).copied()
}

/// Parses a public OpenRouter `/api/v1/models` JSON body into a [`PriceTable`] (`price-plan` P-2).
///
/// Drops variant IDs containing `':'` (e.g. `:batch`), entries missing prompt/completion prices,
/// and entries with negative or non-numeric prices. Never logs the raw response body.
pub fn parse_public_prices_json(raw: &str) -> Result<PriceTable, CatalogError> {
    let parsed: OpenRouterModelsResponse = serde_json::from_str(raw).map_err(|e| {
        CatalogError::Other(sanitize_message(
            &format!("Could not read public price catalog: {e}"),
            None,
            Some(MAX_ERROR_CHARS),
        ))
    })?;

    let mut table = PriceTable::new();
    for item in parsed.data {
        let id = item.id.trim();
        if id.is_empty() || id.contains(':') {
            continue;
        }
        if let Some(price) = item.pricing.as_ref().and_then(parse_openrouter_price) {
            table.insert(id.to_string(), price);
        }
    }
    Ok(table)
}

/// Fetches the public OpenRouter price catalog without sending any credentials (`price-plan` P-2).
pub fn fetch_public_prices() -> Result<PriceTable, CatalogError> {
    fetch_public_prices_from(PUBLIC_PRICE_CATALOG_URL)
}

/// Fetches a public OpenRouter-formatted price catalog from `url` without sending any credentials.
pub fn fetch_public_prices_from(url: &str) -> Result<PriceTable, CatalogError> {
    let valid_url = validate_base_url(url)?;
    let agent = build_agent(ActiveCalls::default(), DEFAULT_CONNECT_TIMEOUT);

    let mut resp = agent
        .get(&valid_url)
        .config()
        .timeout_global(Some(LIST_TIMEOUT))
        .build()
        .call()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(match status {
            401 => CatalogError::BadKey,
            403 => CatalogError::Denied("Access denied to public price catalog.".to_string()),
            404 => CatalogError::NotFound("Public price catalog not found.".to_string()),
            429 => {
                CatalogError::Limited("Rate limit reached for public price catalog.".to_string())
            }
            _ => CatalogError::Other(format!("HTTP {status} error")),
        });
    }

    let raw = resp
        .body_mut()
        .with_config()
        .limit(MAX_CATALOG_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    parse_public_prices_json(&raw)
}

/// Runs a short probe call for `model` and `purpose` using the `reasoning_effort` ladder
/// (`none` -> `minimal` -> `low` -> `{}`) with at most 4 calls (4.2 C-4, C-5, C-6, C-7).
pub fn probe_model(
    _provider: Provider,
    base: &str,
    key: &ApiKey,
    model: &str,
    purpose: ModelPurpose,
    target: Lang,
) -> Result<Probe, CatalogError> {
    let base = validate_base_url(base)?;
    let endpoint = format!("{base}/chat/completions");
    let agent = build_agent(ActiveCalls::default(), DEFAULT_CONNECT_TIMEOUT);

    let ladder: [Option<&str>; 4] = [Some("none"), Some("minimal"), Some("low"), None];
    let timeout = match purpose {
        ModelPurpose::Translate | ModelPurpose::Notes => PROBE_TRANSLATE_TIMEOUT,
        ModelPurpose::Reply => PROBE_REPLY_TIMEOUT,
    };

    for (idx, effort) in ladder.iter().enumerate() {
        let mut extra = BTreeMap::new();
        if let Some(level) = effort {
            extra.insert(
                "reasoning_effort".to_string(),
                Value::String((*level).to_string()),
            );
        }

        let body = build_probe_body(model, purpose, target, &extra)?;
        let started = Instant::now();

        let resp = agent
            .post(&endpoint)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .header("Authorization", &key.authorization_header())
            .send(&body)
            .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            let non_empty = match purpose {
                ModelPurpose::Translate | ModelPurpose::Notes => {
                    read_probe_translate_non_empty(resp, key)?
                }
                ModelPurpose::Reply => read_probe_reply_non_empty(resp, key)?,
            };
            if non_empty {
                let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                return Ok(Probe { latency_ms, extra });
            }
            return Err(CatalogError::Other(
                "Model returned an empty response.".to_string(),
            ));
        }

        let body_text = read_error_body(resp);
        let is_last = idx + 1 == ladder.len();
        if status == 400 && !is_last && is_reasoning_effort_error(&body_text) {
            continue;
        }

        return Err(map_http_error(status, &body_text, key));
    }

    Err(CatalogError::Other("Model test failed.".to_string()))
}

fn list_openai_compat(
    agent: &Agent,
    provider: Provider,
    base: &str,
    key: &ApiKey,
) -> Result<ModelCatalog, CatalogError> {
    let url = format!("{base}/models");
    let mut resp = agent
        .get(&url)
        .config()
        .timeout_global(Some(LIST_TIMEOUT))
        .build()
        .header("Authorization", &key.authorization_header())
        .call()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let body = read_error_body(resp);
        return Err(map_http_error(status, &body, key));
    }

    let raw = resp
        .body_mut()
        .with_config()
        .limit(MAX_CATALOG_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let parsed: OpenAiModelsResponse = serde_json::from_str(&raw).map_err(|e| {
        CatalogError::Other(sanitize_message(
            &format!("Could not read model list response: {e}"),
            Some(key),
            Some(MAX_ERROR_CHARS),
        ))
    })?;

    let entries: Vec<RawModelEntry> = parsed
        .data
        .into_iter()
        .filter_map(|m| {
            let trimmed = m.id.trim();
            if trimmed.is_empty() {
                return None;
            }
            let normalized = if provider == Provider::Gemini {
                trimmed.strip_prefix("models/").unwrap_or(trimmed)
            } else {
                trimmed
            };
            Some(RawModelEntry {
                id: normalized.to_string(),
                kind: classify_model_kind(provider, normalized),
                price: None,
            })
        })
        .collect();

    finalize_catalog(entries)
}

fn list_anthropic(agent: &Agent, base: &str, key: &ApiKey) -> Result<ModelCatalog, CatalogError> {
    let url = format!("{base}/models?limit=1000");
    let mut resp = agent
        .get(&url)
        .config()
        .timeout_global(Some(LIST_TIMEOUT))
        .build()
        .header("x-api-key", key.as_secret())
        .header("anthropic-version", ANTHROPIC_VERSION_HEADER)
        .call()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let body = read_error_body(resp);
        return Err(map_http_error(status, &body, key));
    }

    let raw = resp
        .body_mut()
        .with_config()
        .limit(MAX_CATALOG_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let parsed: OpenAiModelsResponse = serde_json::from_str(&raw).map_err(|e| {
        CatalogError::Other(sanitize_message(
            &format!("Could not read model list response: {e}"),
            Some(key),
            Some(MAX_ERROR_CHARS),
        ))
    })?;

    let entries: Vec<RawModelEntry> = parsed
        .data
        .into_iter()
        .filter_map(|m| {
            let id = m.id.trim();
            if id.is_empty() {
                None
            } else {
                // C-2: Anthropic models are all Chat.
                Some(RawModelEntry {
                    id: id.to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                })
            }
        })
        .collect();

    finalize_catalog(entries)
}

fn list_openrouter(agent: &Agent, base: &str, key: &ApiKey) -> Result<ModelCatalog, CatalogError> {
    // C-1: Validate key first via GET {base}/key.
    let key_url = format!("{base}/key");
    let key_resp = agent
        .get(&key_url)
        .config()
        .timeout_global(Some(LIST_TIMEOUT))
        .build()
        .header("Authorization", &key.authorization_header())
        .call()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let key_status = key_resp.status().as_u16();
    if !(200..300).contains(&key_status) {
        let body = read_error_body(key_resp);
        return Err(map_http_error(key_status, &body, key));
    }
    // Drain key response body so keep-alive socket can be reused.
    let _ = read_error_body(key_resp);

    // Then fetch GET {base}/models.
    let models_url = format!("{base}/models");
    let mut resp = agent
        .get(&models_url)
        .config()
        .timeout_global(Some(LIST_TIMEOUT))
        .build()
        .header("Authorization", &key.authorization_header())
        .call()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let body = read_error_body(resp);
        return Err(map_http_error(status, &body, key));
    }

    let raw = resp
        .body_mut()
        .with_config()
        .limit(MAX_CATALOG_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let parsed: OpenRouterModelsResponse = serde_json::from_str(&raw).map_err(|e| {
        CatalogError::Other(sanitize_message(
            &format!("Could not read model list response: {e}"),
            Some(key),
            Some(MAX_ERROR_CHARS),
        ))
    })?;

    let entries: Vec<RawModelEntry> = parsed
        .data
        .into_iter()
        .filter_map(|m| {
            let id = m.id.trim();
            if id.is_empty() {
                return None;
            }
            let kind = classify_openrouter_kind(id, m.architecture.as_ref());
            let price = m.pricing.as_ref().and_then(parse_openrouter_price);
            Some(RawModelEntry {
                id: id.to_string(),
                kind,
                price,
            })
        })
        .collect();

    finalize_catalog(entries)
}

struct RawModelEntry {
    id: String,
    kind: ModelKind,
    price: Option<Price>,
}

/// Classifies model kind by C-2 substring rules for OpenAI, Gemini, Groq, NVIDIA, and Custom.
pub(crate) fn classify_model_kind(provider: Provider, id: &str) -> ModelKind {
    let lower = id.to_ascii_lowercase();
    if SPEECH_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return ModelKind::Speech;
    }
    if OTHER_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return ModelKind::Other;
    }
    if provider == Provider::OpenAi && lower.ends_with("-pro") {
        return ModelKind::Other;
    }
    ModelKind::Chat
}

fn classify_openrouter_kind(id: &str, arch: Option<&OpenRouterArchitecture>) -> ModelKind {
    if let Some(a) = arch {
        if let Some(ref outputs) = a.output_modalities {
            if outputs.iter().any(|m| m.eq_ignore_ascii_case("text")) {
                return ModelKind::Chat;
            }
            if outputs.iter().any(|m| m.eq_ignore_ascii_case("audio")) {
                return ModelKind::Speech;
            }
            return ModelKind::Other;
        }
    }
    classify_model_kind(Provider::OpenRouter, id)
}

fn parse_openrouter_price(pricing: &OpenRouterPricing) -> Option<Price> {
    let prompt_per_tok = parse_json_f64(pricing.prompt.as_ref()?)?;
    let completion_per_tok = parse_json_f64(pricing.completion.as_ref()?)?;
    if !prompt_per_tok.is_finite()
        || !completion_per_tok.is_finite()
        || prompt_per_tok < 0.0
        || completion_per_tok < 0.0
    {
        return None;
    }
    let input = prompt_per_tok * 1_000_000.0;
    let output = completion_per_tok * 1_000_000.0;
    let cached_input = pricing
        .input_cache_read
        .as_ref()
        .and_then(parse_json_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map_or(input, |v| v * 1_000_000.0);

    Some(Price {
        input,
        cached_input,
        output,
    })
}

fn parse_json_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// Strips a trailing `-YYYY-MM-DD` or `-YYYYMMDD` date suffix from a model ID.
pub(crate) fn strip_date_suffix(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    // -YYYY-MM-DD (11 bytes)
    if bytes.len() > 11 {
        let tail = &bytes[bytes.len() - 11..];
        if tail[0] == b'-'
            && tail[1..5].iter().all(u8::is_ascii_digit)
            && tail[5] == b'-'
            && tail[6..8].iter().all(u8::is_ascii_digit)
            && tail[8] == b'-'
            && tail[9..11].iter().all(u8::is_ascii_digit)
        {
            return Some(&id[..bytes.len() - 11]);
        }
    }
    strip_compact_date_suffix(id)
}

fn strip_compact_date_suffix(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    // -YYYYMMDD (9 bytes)
    if bytes.len() > 9 {
        let tail = &bytes[bytes.len() - 9..];
        if tail[0] == b'-' && tail[1..9].iter().all(u8::is_ascii_digit) {
            return Some(&id[..bytes.len() - 9]);
        }
    }
    None
}

fn replace_digit_hyphens_with_dots(id: &str) -> String {
    let bytes = id.as_bytes();
    let mut out = String::with_capacity(id.len());
    for (i, ch) in id.char_indices() {
        if ch == '-'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            out.push('.');
        } else {
            out.push(ch);
        }
    }
    out
}

fn finalize_catalog(entries: Vec<RawModelEntry>) -> Result<ModelCatalog, CatalogError> {
    let built_in_prices = PriceTable::with_defaults();
    let all_ids: HashSet<String> = entries.iter().map(|e| e.id.clone()).collect();
    let mut seen = HashSet::new();

    let mut chat = Vec::new();
    let mut speech = Vec::new();
    let mut other_count = 0usize;

    for entry in entries {
        if !seen.insert(entry.id.clone()) {
            continue;
        }
        // C-2: Hide dated snapshots when the undated base ID exists in the same catalog.
        if let Some(base) = strip_date_suffix(&entry.id) {
            if all_ids.contains(base) {
                continue;
            }
        }

        let price = entry
            .price
            .or_else(|| built_in_prices.get(&entry.id).copied());

        match entry.kind {
            ModelKind::Chat => chat.push(ModelInfo {
                id: entry.id,
                kind: ModelKind::Chat,
                price,
                suggested: false,
            }),
            ModelKind::Speech => speech.push(ModelInfo {
                id: entry.id,
                kind: ModelKind::Speech,
                price,
                suggested: false,
            }),
            ModelKind::Other => {
                other_count += 1;
            }
        }
    }

    if chat.is_empty() {
        return Err(CatalogError::Other(
            "No chat models available for this key.".to_string(),
        ));
    }

    apply_suggested_and_sort(&mut chat);
    speech.sort_by(|a, b| a.id.cmp(&b.id));

    Ok(ModelCatalog {
        chat,
        speech,
        other_count,
    })
}

/// Applies C-3 suggested-model selection (at most one) and sorts `suggested` first, then `id` asc.
pub(crate) fn apply_suggested_and_sort(chat: &mut [ModelInfo]) {
    for m in chat.iter_mut() {
        m.suggested = false;
    }

    // 1. Exact gpt-5.4-mini or openai/gpt-5.4-mini
    let suggested_idx = chat
        .iter()
        .position(|m| m.id == "gpt-5.4-mini" || m.id == "openai/gpt-5.4-mini")
        .or_else(|| {
            // 2. Keyword priority order, smallest `id` ascending within the winning keyword.
            for kw in SUGGESTED_KEYWORDS {
                let winner = chat
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.id.to_ascii_lowercase().contains(kw))
                    .min_by(|(_, a), (_, b)| a.id.cmp(&b.id))
                    .map(|(idx, _)| idx);
                if winner.is_some() {
                    return winner;
                }
            }
            None
        });

    if let Some(idx) = suggested_idx {
        chat[idx].suggested = true;
    }

    chat.sort_by(|a, b| b.suggested.cmp(&a.suggested).then_with(|| a.id.cmp(&b.id)));
}

fn build_probe_body(
    model: &str,
    purpose: ModelPurpose,
    target: Lang,
    extra: &BTreeMap<String, Value>,
) -> Result<Vec<u8>, CatalogError> {
    let mut root = Map::new();
    root.insert("model".to_string(), Value::String(model.to_string()));

    match purpose {
        ModelPurpose::Translate | ModelPurpose::Notes => {
            let system = translate_system_prompt(Some(Lang::En), target);
            let user = format!("{TRANSLATE_MARKER} {PROBE_SENTENCE} {TRANSLATE_MARKER}");
            root.insert(
                "messages".to_string(),
                Value::Array(vec![
                    json_message("system", &system),
                    json_message("user", &user),
                ]),
            );
            for (k, v) in extra {
                if k != "model" && k != "messages" {
                    root.insert(k.clone(), v.clone());
                }
            }
        }
        ModelPurpose::Reply => {
            let system = reply_system_prompt(Some(Lang::En), target);
            let user = format!("Transcript (oldest first):\n- {PROBE_SENTENCE}");
            let mut stream_options = Map::new();
            stream_options.insert("include_usage".to_string(), Value::Bool(true));

            root.insert(
                "messages".to_string(),
                Value::Array(vec![
                    json_message("system", &system),
                    json_message("user", &user),
                ]),
            );
            root.insert("stream".to_string(), Value::Bool(true));
            root.insert("stream_options".to_string(), Value::Object(stream_options));
            for (k, v) in extra {
                if !matches!(
                    k.as_str(),
                    "model" | "messages" | "stream" | "stream_options"
                ) {
                    root.insert(k.clone(), v.clone());
                }
            }
        }
    }

    serde_json::to_vec(&Value::Object(root))
        .map_err(|e| CatalogError::Other(format!("Could not serialize test request: {e}")))
}

fn json_message(role: &str, content: &str) -> Value {
    let mut map = Map::new();
    map.insert("role".to_string(), Value::String(role.to_string()));
    map.insert("content".to_string(), Value::String(content.to_string()));
    Value::Object(map)
}

fn read_probe_translate_non_empty(
    mut resp: Response<Body>,
    key: &ApiKey,
) -> Result<bool, CatalogError> {
    let raw = resp
        .body_mut()
        .with_config()
        .limit(MAX_PROBE_BODY_BYTES)
        .read_to_string()
        .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;

    let parsed: ChatCompletionResponse = serde_json::from_str(&raw).map_err(|e| {
        CatalogError::Other(sanitize_message(
            &format!("Could not read test response: {e}"),
            Some(key),
            Some(MAX_ERROR_CHARS),
        ))
    })?;

    let content = parsed
        .choices
        .first()
        .and_then(|c| c.message.as_ref())
        .and_then(|m| m.content.as_deref())
        .unwrap_or("");
    Ok(!clean_translation(content).trim().is_empty())
}

fn read_probe_reply_non_empty(resp: Response<Body>, key: &ApiKey) -> Result<bool, CatalogError> {
    let reader = resp.into_body().into_reader();
    let mut buf_reader = BufReader::new(reader);
    let mut raw_line = Vec::new();
    let mut accumulated = String::new();
    let mut raw_fallback = String::new();
    let mut saw_sse_data = false;

    loop {
        raw_line.clear();
        let bytes_read = buf_reader
            .read_until(b'\n', &mut raw_line)
            .map_err(|_| CatalogError::Network("Check your internet connection.".to_string()))?;
        if bytes_read == 0 {
            break;
        }

        let line = String::from_utf8_lossy(&raw_line);
        if raw_fallback.len() < 64 * 1024 {
            raw_fallback.push_str(&line);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let Some(rest) = trimmed.strip_prefix("data:") else {
            continue;
        };
        saw_sse_data = true;
        let payload = rest.strip_prefix(' ').unwrap_or(rest).trim();
        if payload.is_empty() {
            continue;
        }
        if payload == "[DONE]" {
            break;
        }

        let chunk: StreamChunk = serde_json::from_str(payload).map_err(|e| {
            CatalogError::Other(sanitize_message(
                &format!("Could not read streaming test response: {e}"),
                Some(key),
                Some(MAX_ERROR_CHARS),
            ))
        })?;

        if let Some(delta) = chunk
            .choices
            .first()
            .and_then(|c| c.delta.as_ref())
            .and_then(|d| d.content.as_deref())
        {
            accumulated.push_str(delta);
        }
    }

    if saw_sse_data {
        return Ok(!accumulated.trim().is_empty());
    }

    // Fallback if a compatible provider returned non-SSE JSON despite stream=true.
    if let Ok(parsed) = serde_json::from_str::<ChatCompletionResponse>(&raw_fallback) {
        let content = parsed
            .choices
            .first()
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.as_deref())
            .unwrap_or("");
        return Ok(!content.trim().is_empty());
    }

    Ok(false)
}

fn read_error_body(mut resp: Response<Body>) -> String {
    resp.body_mut()
        .with_config()
        .limit(MAX_ERROR_BODY_BYTES)
        .read_to_string()
        .unwrap_or_default()
}

fn is_reasoning_effort_error(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("reasoning") || lower.contains("effort")
}

/// Maps an HTTP error status and raw response body to a sanitized [`CatalogError`] (C-6).
pub(crate) fn map_http_error(status: u16, raw_body: &str, key: &ApiKey) -> CatalogError {
    match status {
        401 => CatalogError::BadKey,
        403 => CatalogError::Denied("This key cannot access this model.".to_string()),
        404 => CatalogError::NotFound("Model not found.".to_string()),
        429 => CatalogError::Limited("Check your rate limit or account balance.".to_string()),
        _ => {
            let extracted = extract_error_message(raw_body);
            let sanitized = sanitize_message(extracted.trim(), Some(key), Some(MAX_ERROR_CHARS));
            let msg = if sanitized.is_empty() {
                format!("HTTP {status} error")
            } else {
                sanitized
            };
            CatalogError::Other(msg)
        }
    }
}

fn extract_error_message(raw_body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(raw_body) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
        {
            return msg.to_string();
        }
        if let Some(msg) = val.get("message").and_then(Value::as_str) {
            return msg.to_string();
        }
    }
    raw_body.to_string()
}

#[derive(Deserialize)]
struct OpenAiModelsResponse {
    #[serde(default)]
    data: Vec<OpenAiModelItem>,
}

#[derive(Deserialize)]
struct OpenAiModelItem {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct OpenRouterModelsResponse {
    #[serde(default)]
    data: Vec<OpenRouterModelItem>,
}

#[derive(Deserialize)]
struct OpenRouterModelItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    architecture: Option<OpenRouterArchitecture>,
    #[serde(default)]
    pricing: Option<OpenRouterPricing>,
}

#[derive(Deserialize)]
struct OpenRouterArchitecture {
    #[serde(default)]
    output_modalities: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct OpenRouterPricing {
    #[serde(default)]
    prompt: Option<Value>,
    #[serde(default)]
    completion: Option<Value>,
    #[serde(default)]
    input_cache_read: Option<Value>,
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatMessage>,
}

#[derive(Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
}

#[derive(Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_date_suffix_handles_iso_and_compact_dates() {
        assert_eq!(strip_date_suffix("gpt-4o-2024-08-06"), Some("gpt-4o"));
        assert_eq!(
            strip_date_suffix("claude-haiku-4-5-20251001"),
            Some("claude-haiku-4-5")
        );
        assert_eq!(strip_date_suffix("gpt-5.4-mini"), None);
        assert_eq!(strip_date_suffix("llama-3.1-8b"), None);
    }

    #[test]
    fn c_t2_suggested_model_selection_and_sorting() {
        // 1. Exact gpt-5.4-mini wins over flash-lite
        let mut list1 = vec![
            ModelInfo {
                id: "gemini-2.5-flash-lite".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "gpt-5.4-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "alpha-model".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        apply_suggested_and_sort(&mut list1);
        assert_eq!(list1[0].id, "gpt-5.4-mini");
        assert!(list1[0].suggested);
        assert_eq!(list1[1].id, "alpha-model");
        assert!(!list1[1].suggested);
        assert_eq!(list1[2].id, "gemini-2.5-flash-lite");

        // 2. OpenRouter exact openai/gpt-5.4-mini
        let mut list2 = vec![
            ModelInfo {
                id: "google/gemini-2.5-flash-lite".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "openai/gpt-5.4-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        apply_suggested_and_sort(&mut list2);
        assert_eq!(list2[0].id, "openai/gpt-5.4-mini");
        assert!(list2[0].suggested);

        // 3. Keyword priority: flash-lite > flash > haiku > mini > nano > instant > 8b > 20b
        let mut list3 = vec![
            ModelInfo {
                id: "llama-3.1-8b-instant".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "z-model-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "a-model-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "claude-haiku-4-5".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        apply_suggested_and_sort(&mut list3);
        assert_eq!(list3[0].id, "claude-haiku-4-5");
        assert!(list3[0].suggested);
        assert_eq!(list3.iter().filter(|m| m.suggested).count(), 1);
        // Remainder sorted ascending by id
        assert_eq!(list3[1].id, "a-model-mini");
        assert_eq!(list3[2].id, "llama-3.1-8b-instant");
        assert_eq!(list3[3].id, "z-model-mini");

        // 4. Tie within same keyword picks ascending id
        let mut list4 = vec![
            ModelInfo {
                id: "z-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "a-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        apply_suggested_and_sort(&mut list4);
        assert_eq!(list4[0].id, "a-mini");
        assert!(list4[0].suggested);

        // 5. No match => none suggested, sorted ascending
        let mut list5 = vec![
            ModelInfo {
                id: "zeta".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "alpha".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        apply_suggested_and_sort(&mut list5);
        assert!(list5.iter().all(|m| !m.suggested));
        assert_eq!(list5[0].id, "alpha");
        assert_eq!(list5[1].id, "zeta");
    }

    #[test]
    fn c_t4_error_messages_and_key_redaction() {
        let key = ApiKey::new("sk-secret-do-not-leak-9999").expect("key");

        assert_eq!(map_http_error(401, "bad key", &key), CatalogError::BadKey);
        assert_eq!(CatalogError::BadKey.to_string(), "Invalid API key.");
        assert_eq!(
            map_http_error(403, "forbidden", &key),
            CatalogError::Denied("This key cannot access this model.".to_string())
        );
        assert_eq!(
            map_http_error(404, "not found", &key),
            CatalogError::NotFound("Model not found.".to_string())
        );
        assert_eq!(
            map_http_error(429, "rate limit", &key),
            CatalogError::Limited("Check your rate limit or account balance.".to_string())
        );

        let leaking_body = r#"{"error":{"message":"invalid key sk-secret-do-not-leak-9999 with Authorization: Bearer sk-another-secret"}}"#;
        let err = map_http_error(400, leaking_body, &key);
        let msg = err.to_string();
        assert!(!msg.contains("sk-secret-do-not-leak-9999"));
        assert!(!msg.contains("sk-another-secret"));
        assert!(msg.contains("[REDACTED]"));
        assert!(msg.chars().count() <= 300);
    }

    #[test]
    fn c_t5_validate_base_url_enforces_https_and_loopback_exception() {
        assert_eq!(
            validate_base_url("https://api.example.com/v1/").unwrap(),
            "https://api.example.com/v1"
        );
        assert_eq!(
            validate_base_url("http://localhost:1234/v1/").unwrap(),
            "http://localhost:1234/v1"
        );
        assert_eq!(
            validate_base_url("http://127.0.0.1:8080/v1").unwrap(),
            "http://127.0.0.1:8080/v1"
        );
        assert!(validate_base_url("http://example.com/v1").is_err());
        assert!(validate_base_url("http://localhost.evil.com/v1").is_err());
        assert!(validate_base_url("http://127.0.0.1.evil.com/v1").is_err());
        assert!(validate_base_url("ftp://example.com").is_err());
        assert!(validate_base_url("   ").is_err());
    }
}

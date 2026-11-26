//! Model listing and short probe contract (`onboard-plan` section 3.2).
//!
//! M0 provides the contract types and placeholder functions; M1 implements the HTTP catalog
//! fetching and probe ladder (section 4.2 C-1..C-7).

use std::collections::BTreeMap;

use rtt_core::{Lang, ModelInfo, ModelPurpose, Provider};

use crate::ApiKey;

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
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Categorized user-facing Korean errors for model listing and probing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogError {
    /// HTTP 401 unauthorized / invalid key.
    #[error("키가 올바르지 않습니다.")]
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

/// Lists models available for `key` at `provider`/`base`.
///
/// M0 placeholder: full HTTP implementation lands in M1 (section 4.2).
pub fn list_models(
    _provider: Provider,
    _base: &str,
    _key: &ApiKey,
) -> Result<ModelCatalog, CatalogError> {
    Err(CatalogError::Other(
        "모델 목록 기능은 아직 구현되지 않았습니다.".to_string(),
    ))
}

/// Runs a short probe call for `model` and `purpose` using the `reasoning_effort` ladder.
///
/// M0 placeholder: full HTTP implementation lands in M1 (section 4.2).
pub fn probe_model(
    _provider: Provider,
    _base: &str,
    _key: &ApiKey,
    _model: &str,
    _purpose: ModelPurpose,
    _target: Lang,
) -> Result<Probe, CatalogError> {
    Err(CatalogError::Other(
        "모델 시험 기능은 아직 구현되지 않았습니다.".to_string(),
    ))
}

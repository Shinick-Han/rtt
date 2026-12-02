//! LLM translation and reply suggestion contract (W4 -> W2).

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{CancelToken, Lang, SentenceId};

/// Token usage reported by an LLM call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Model identifier that produced the response.
    pub model: String,
    /// Total input tokens including cached tokens.
    pub input_tokens: u64,
    /// Subset of `input_tokens` served from prompt cache.
    pub cached_input_tokens: u64,
    /// Output (completion) tokens generated.
    pub output_tokens: u64,
}

/// A previously translated source/translation pair passed as translation context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPair {
    /// Original source sentence.
    pub source: String,
    /// Corresponding translation.
    pub translation: String,
}

/// One terminology / proper-noun entry from `glossary.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
    /// Canonical term or proper noun (e.g. "Stackbite").
    pub term: String,
    /// Known speech-to-text mishearings or aliases (e.g. ["stack byte", "stack bite"]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Optional short domain hint (e.g. "multi-agent workspace").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Session context shared across translation, reply, and Say prompts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptContext {
    /// Session topic or domain hint (CLI `--topic` or `config.json` `context_hint`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Compact bullet points from active session notes (or recent previous note on cold start).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Local terminology and ASR-alias entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub glossary: Vec<GlossaryEntry>,
    /// Compact background excerpts retrieved from local knowledge (e.g. Obsidian vault in M2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background: Vec<String>,
}

impl PromptContext {
    /// Returns `true` when there is no non-blank topic, no notes, no glossary entries, and no
    /// background excerpts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.topic.as_deref().is_none_or(|t| t.trim().is_empty())
            && self.notes.is_empty()
            && self.glossary.is_empty()
            && self.background.is_empty()
    }
}

/// Startup result of loading vault-derived glossary terms (`m2-obsidian-rag-plan` M2-C1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultGlossaryLoad {
    /// Vault note titles and aliases ordered by link degree and recency.
    pub entries: Vec<GlossaryEntry>,
    /// Optional user-facing startup notice when the configured vault could not be queried.
    pub notice: Option<String>,
}

/// Background local knowledge-base retriever feeding [`PromptContext`] (`m2-obsidian-rag-plan` M2-C1).
pub trait VaultContextSource: Send + Sync {
    /// Loads domain/project/entity glossary entries from the vault once on startup.
    fn load_glossary(&self) -> VaultGlossaryLoad;
    /// Retrieves compact background excerpts relevant to `terms` (most relevant first).
    fn search_background(&self, terms: &[String]) -> Vec<String>;
}

/// Request to translate a single caption sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslateRequest {
    /// Identifier of the sentence being translated.
    pub id: SentenceId,
    /// Source sentence text to translate.
    pub text: String,
    /// Prior translated pairs ordered oldest first; may be empty.
    pub context: Vec<ContextPair>,
    /// Language the sentence was heard in; `None` lets the model detect it.
    pub source: Option<Lang>,
    /// Language to translate into.
    pub target: Lang,
    /// Session context (topic, notes, glossary) for the system prompt; `None` adds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_context: Option<PromptContext>,
}

/// Successful translation result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslateOutput {
    /// Translated text with marker emoji and surrounding whitespace removed.
    pub text: String,
    /// Token usage reported by the provider.
    pub usage: Usage,
    /// End-to-end call latency in milliseconds.
    pub latency_ms: u32,
}

/// Request to suggest conversational replies for recent caption lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequest {
    /// Recent transcript lines ordered oldest first (up to 8 lines).
    pub lines: Vec<String>,
    /// Conversation language; replies are written in it. `None` = the transcript's own language.
    pub conversation: Option<Lang>,
    /// Language of the glosses (translations of the target sentence and of each reply).
    pub gloss: Lang,
    /// Session context (topic, notes, glossary) for the system prompt; `None` adds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_context: Option<PromptContext>,
}

/// One suggested reply in the conversation language with an optional gloss translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyPair {
    /// Suggested reply in the conversation language.
    pub text: String,
    /// Its translation into the gloss language; `None` when no gloss was requested.
    pub gloss: Option<String>,
}

/// Structured reply suggestion parsed from the model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplySet {
    /// The last sentence the replies answer, in the conversation language (without `▶`).
    pub target_text: String,
    /// Its translation into the gloss language; `None` when no gloss was requested.
    pub target_gloss: Option<String>,
    /// Suggested reply pairs.
    pub replies: Vec<ReplyPair>,
}

/// Result of a reply suggestion call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyOutput {
    /// Full raw text streamed from the model.
    pub raw: String,
    /// Parsed structured reply set, or `None` if parsing did not yield at least one reply pair.
    pub parsed: Option<ReplySet>,
    /// Token usage reported by the provider.
    pub usage: Usage,
}

/// Failure modes for LLM translation and reply suggestion calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
pub enum LlmError {
    /// Cancelled via [`CancelToken`].
    #[error("LLM request cancelled")]
    Cancelled,
    /// Request exceeded its timeout budget.
    #[error("LLM request timed out")]
    Timeout,
    /// Transport-level network error.
    #[error("network error: {0}")]
    Network(String),
    /// Provider returned HTTP 429 rate-limit response.
    #[error("rate limited (retry_after_ms={retry_after_ms:?})")]
    RateLimited {
        /// Optional server-advised backoff in milliseconds from `Retry-After`.
        retry_after_ms: Option<u64>,
    },
    /// Provider returned a non-2xx HTTP status (other than 429).
    /// `message` is truncated to at most 300 characters and never contains API keys.
    #[error("API error (HTTP {status}): {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Sanitized, truncated error message.
        message: String,
    },
    /// Required `OPENAI_API_KEY` was not configured.
    #[error("OPENAI_API_KEY is not set")]
    MissingKey,
    /// Response body was malformed or missing expected fields.
    #[error("bad LLM response: {0}")]
    BadResponse(String),
}

/// Request to translate what the user wants to say (`Say` pane).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeRequest {
    /// Sentence written by the user in their own language.
    pub text: String,
    /// Recent closed source caption lines, oldest first (up to 4 lines), for tone and terminology.
    pub context: Vec<String>,
    /// User's language (`languages.target`).
    pub source: Lang,
    /// Conversation language to translate into.
    pub target: Lang,
    /// Session context (topic, notes, glossary) for the system prompt; `None` adds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_context: Option<PromptContext>,
}

/// Synchronous translator interface.
pub trait Translator: Send + Sync {
    /// Translates `req`, aborting promptly with [`LlmError::Cancelled`] when `cancel` is triggered.
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError>;

    /// Translates what the user wants to say (`Say` pane).
    ///
    /// Default implementation delegates to [`Translator::translate`] with
    /// `SentenceId(0)`, empty context, `source: Some(req.source)`, `target: req.target`,
    /// and the request's `prompt_context`.
    fn compose(
        &self,
        req: &ComposeRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let fallback = TranslateRequest {
            id: SentenceId(0),
            text: req.text.clone(),
            context: Vec::new(),
            source: Some(req.source),
            target: req.target,
            prompt_context: req.prompt_context.clone(),
        };
        self.translate(&fallback, cancel)
    }
}

/// Synchronous streaming reply suggester interface.
pub trait ReplySuggester: Send + Sync {
    /// Generates reply suggestions for `req`.
    /// `on_delta` receives the full accumulated text so far, not just the latest increment.
    fn suggest(
        &self,
        req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError>;
}

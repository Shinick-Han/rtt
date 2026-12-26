//! LLM translation and reply suggestion contract (W4 -> W2).

use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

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
    /// User-facing CLI failure without subprocess or transcript contents.
    #[error("{0}")]
    Cli(String),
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

    /// Suggest with the target selected at request time.
    fn suggest_with_backend(
        &self,
        req: &ReplyRequest,
        _target: &ReplyBackend,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        self.suggest(req, on_delta, cancel)
    }
}

/// Local agents that can continue an existing conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliAgentKind {
    /// Claude Code.
    Claude,
    /// Codex CLI.
    Codex,
    /// Pi coding agent.
    Pi,
    /// OpenCode CLI.
    #[serde(rename = "opencode")]
    OpenCode,
    /// Antigravity CLI (`agy`).
    Agy,
}

impl CliAgentKind {
    /// All supported agents in display order.
    pub const ALL: [Self; 5] = [
        Self::Claude,
        Self::Codex,
        Self::Pi,
        Self::OpenCode,
        Self::Agy,
    ];

    /// Executable name and flag value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
            Self::Agy => "agy",
        }
    }

    /// Parse a CLI agent flag or provider identifier.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|a| a.as_str().eq_ignore_ascii_case(name))
    }

    /// Short display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
            Self::Agy => "Antigravity",
        }
    }

    /// Least permissive mode this agent can enforce.
    pub fn default_tool_mode(self) -> CliToolMode {
        if matches!(self, Self::Codex | Self::Agy) {
            CliToolMode::ReadOnly
        } else {
            CliToolMode::NoTools
        }
    }

    /// Whether the agent can enforce this policy.
    pub fn supports_tool_mode(self, mode: CliToolMode) -> bool {
        !matches!(
            (self, mode),
            (Self::Codex | Self::Agy, CliToolMode::NoTools)
        )
    }
}

/// Source tab in the reply coach picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoachTab {
    /// Live StackBite seats across all supported CLIs.
    Seats,
    /// Claude Code sessions.
    Claude,
    /// Codex CLI sessions.
    Codex,
    /// Pi sessions.
    Pi,
    /// OpenCode sessions.
    #[serde(rename = "opencode")]
    OpenCode,
    /// Antigravity (`agy`) sessions.
    Agy,
}

impl CoachTab {
    /// All picker tabs in display order.
    pub const ALL: [Self; 6] = [
        Self::Seats,
        Self::Claude,
        Self::Codex,
        Self::Pi,
        Self::OpenCode,
        Self::Agy,
    ];

    /// Compact tab header label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Seats => "Seats",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
            Self::Agy => "Agy",
        }
    }

    /// Corresponding tab for a CLI agent.
    pub const fn from_agent(agent: CliAgentKind) -> Self {
        match agent {
            CliAgentKind::Claude => Self::Claude,
            CliAgentKind::Codex => Self::Codex,
            CliAgentKind::Pi => Self::Pi,
            CliAgentKind::OpenCode => Self::OpenCode,
            CliAgentKind::Agy => Self::Agy,
        }
    }

    /// CLI agent owned by this tab, or `None` for [`Self::Seats`].
    pub const fn agent(self) -> Option<CliAgentKind> {
        match self {
            Self::Seats => None,
            Self::Claude => Some(CliAgentKind::Claude),
            Self::Codex => Some(CliAgentKind::Codex),
            Self::Pi => Some(CliAgentKind::Pi),
            Self::OpenCode => Some(CliAgentKind::OpenCode),
            Self::Agy => Some(CliAgentKind::Agy),
        }
    }

    /// Previous tab in display order (wraps around).
    pub const fn prev(self) -> Self {
        match self {
            Self::Seats => Self::Agy,
            Self::Claude => Self::Seats,
            Self::Codex => Self::Claude,
            Self::Pi => Self::Codex,
            Self::OpenCode => Self::Pi,
            Self::Agy => Self::OpenCode,
        }
    }

    /// Next tab in display order (wraps around).
    pub const fn next(self) -> Self {
        match self {
            Self::Seats => Self::Claude,
            Self::Claude => Self::Codex,
            Self::Codex => Self::Pi,
            Self::Pi => Self::OpenCode,
            Self::OpenCode => Self::Agy,
            Self::Agy => Self::Seats,
        }
    }
}

/// Tool policy enforced for a single CLI turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliToolMode {
    /// Only session memory.
    #[default]
    NoTools,
    /// Permit read-only inspection.
    ReadOnly,
}

impl CliToolMode {
    /// Canonical flag spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoTools => "no-tools",
            Self::ReadOnly => "read-only",
        }
    }
    /// Parse a reply tools flag.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" | "no-tools" => Some(Self::NoTools),
            "read-only" => Some(Self::ReadOnly),
            _ => None,
        }
    }
    /// Short display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::NoTools => "No tools",
            Self::ReadOnly => "Read-only",
        }
    }
    /// Return the other mode.
    pub fn toggle(self) -> Self {
        match self {
            Self::NoTools => Self::ReadOnly,
            Self::ReadOnly => Self::NoTools,
        }
    }
}

/// Persisted selection for the reply coach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ReplyBackend {
    /// Configured API reply model.
    #[default]
    Api,
    /// Continue a concrete existing session.
    CliSession {
        /// CLI to launch.
        agent: CliAgentKind,
        /// Resolved provider session ID.
        session_id: String,
        /// Absolute JSONL path for Pi.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_path: Option<PathBuf>,
        /// Session working directory.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        /// Folder basename or seat role, never a prompt.
        #[serde(default)]
        label: String,
        /// Requested hard tool policy.
        #[serde(default)]
        tool_mode: CliToolMode,
    },
}

impl ReplyBackend {
    /// Whether this selection runs a local CLI.
    pub fn is_cli(&self) -> bool {
        matches!(self, Self::CliSession { .. })
    }

    /// Compact display name for the active coach.
    pub fn short_label(&self, api_model: &str) -> String {
        match self {
            Self::Api => format!("API · {api_model}"),
            Self::CliSession {
                agent,
                label,
                tool_mode,
                ..
            } => {
                let suffix = if label.is_empty() {
                    String::new()
                } else {
                    format!(" · {label}")
                };
                format!("{}{suffix} ({})", agent.label(), tool_mode.label())
            }
        }
    }
}

/// Discovery metadata for the live picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliSessionCandidate {
    /// Owning CLI.
    pub agent: CliAgentKind,
    /// Provider session ID.
    pub session_id: String,
    /// Absolute JSONL path for Pi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_path: Option<PathBuf>,
    /// Session working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Folder or seat name suitable for persistence.
    pub safe_label: String,
    /// In-memory title or prompt preview.
    pub title: String,
    /// Last activity in Unix milliseconds.
    pub updated_ms: u64,
    /// Role of a live seat matched by provider session ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stackbite_seat: Option<String>,
}

/// One lazily loaded page of sessions for a single reply coach tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliSessionPage {
    /// Tab this page belongs to.
    pub tab: CoachTab,
    /// Starting index within the tab's snapshot (`0` on refresh).
    pub offset: usize,
    /// Actual cursor after scanning this page (advances past skipped/corrupt entries).
    pub next_offset: usize,
    /// Sessions returned in this page.
    pub items: Vec<CliSessionCandidate>,
    /// Total entries in the tab's current snapshot.
    pub total: usize,
    /// Whether additional entries remain after `next_offset`.
    pub has_more: bool,
    /// Discovery failures safe to show in the UI.
    pub problems: Vec<String>,
    /// Complete `(agent, session_id, role_title)` list of all alive StackBite seats,
    /// populated on [`CoachTab::Seats`] page 0 so the UI syncs `[SB]` badges across all tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat_tags: Option<Vec<(CliAgentKind, String, String)>>,
}

/// Cancellable, paginated discovery for the settings controller.
pub trait CliSessionLister: Send + Sync {
    /// Load one page of sessions for `tab` starting at `offset`.
    /// When `refresh` is `true`, discard any cached snapshot for `tab` and start at `0`.
    fn list_page(
        &self,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
        cancel: &CancelToken,
    ) -> CliSessionPage;
}

/// Shared selection sampled once when a reply is requested.
#[derive(Clone, Default)]
pub struct SharedReplyBackend(Arc<RwLock<ReplyBackend>>);

impl SharedReplyBackend {
    /// Initialize from the loaded configuration.
    pub fn new(target: ReplyBackend) -> Self {
        Self(Arc::new(RwLock::new(target)))
    }
    /// Snapshot the current selection.
    pub fn get(&self) -> ReplyBackend {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    /// Replace the selection for future turns.
    pub fn set(&self, target: ReplyBackend) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = target;
    }
    /// Whether the current selection uses a local CLI.
    pub fn is_cli(&self) -> bool {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_cli()
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    #[test]
    fn tool_support_and_wire_names() {
        for agent in CliAgentKind::ALL {
            assert_eq!(CliAgentKind::parse(agent.as_str()), Some(agent));
            assert_eq!(serde_json::to_value(agent).unwrap(), agent.as_str());
            assert!(agent.supports_tool_mode(agent.default_tool_mode()));
            assert!(agent.supports_tool_mode(CliToolMode::ReadOnly));
            assert_eq!(
                agent.supports_tool_mode(CliToolMode::NoTools),
                !matches!(agent, CliAgentKind::Codex | CliAgentKind::Agy)
            );
            assert_eq!(CoachTab::from_agent(agent).agent(), Some(agent));
        }
        assert_eq!(CoachTab::Seats.agent(), None);
        assert_eq!(CoachTab::Seats.prev(), CoachTab::Agy);
        assert_eq!(CoachTab::Agy.next(), CoachTab::Seats);
        for tab in CoachTab::ALL {
            assert_eq!(tab.next().prev(), tab);
            assert_eq!(tab.prev().next(), tab);
            let encoded = serde_json::to_string(&tab).unwrap();
            assert_eq!(serde_json::from_str::<CoachTab>(&encoded).unwrap(), tab);
        }
        let page = CliSessionPage {
            tab: CoachTab::Seats,
            offset: 0,
            next_offset: 0,
            items: Vec::new(),
            total: 0,
            has_more: false,
            problems: Vec::new(),
            seat_tags: Some(vec![(CliAgentKind::Agy, "cid-1".into(), "Main".into())]),
        };
        let page_json = serde_json::to_string(&page).unwrap();
        assert_eq!(
            serde_json::from_str::<CliSessionPage>(&page_json).unwrap(),
            page
        );
        assert_eq!(CliToolMode::parse("none"), Some(CliToolMode::NoTools));
        for mode in [CliToolMode::NoTools, CliToolMode::ReadOnly] {
            assert_eq!(mode.toggle().toggle(), mode);
            assert_eq!(CliToolMode::parse(mode.as_str()), Some(mode));
        }
    }
}

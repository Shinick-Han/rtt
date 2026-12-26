#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Shared contracts, data types, traits, configuration defaults, and pure pricing
//! logic for the RTT workspace.

pub mod captions;
pub mod clock;
pub mod config;
pub mod cost;
pub mod lang;
pub mod llm;
pub mod notes;
pub mod provider;
pub mod speaker;
pub mod ui;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use captions::{
    AudioOrigin, CaptionEvent, CaptionSink, CaptionSource, Phase, SentenceUpdate, SourceStatus,
};
pub use clock::{Clock, SystemClock};
pub use config::{Config, SttBackend};
pub use cost::{Price, PriceTable, SharedPriceTable};
pub use lang::{CaptionLocale, FixedLanguages, Lang, LanguageSettings, LanguageView};
pub use llm::{
    CliAgentKind, CliSessionCandidate, CliSessionLister, CliSessionPage, CliToolMode, CoachTab,
    ComposeRequest, ContextPair, GlossaryEntry, LlmError, PromptContext, ReplyBackend, ReplyOutput,
    ReplyPair, ReplyRequest, ReplySet, ReplySuggester, SharedReplyBackend, TranslateOutput,
    TranslateRequest, Translator, Usage, VaultContextSource, VaultGlossaryLoad,
};
pub use notes::*;
pub use provider::{
    FixedAvailability, KeyOrigin, LlmAvailability, ModelInfo, ModelKind, ModelPurpose, Provider,
    SecretText,
};
pub use speaker::{SpeakerEmbedder, SpeakerProfile, SpeakerProfileStore};
pub use ui::{
    ComposeId, ComposeState, EntryState, LogEntry, RangeSummaryState, RangeSummaryView, ReplyState,
    SaveOutcome, SaveRange, Speaker, SpeakerSummary, StatsSnapshot, UiCommand, UiCommandSink,
    UiSink, UiUpdate,
};

/// Monotonically incremented contract version for `rtt-core`.
pub const CONTRACT_VERSION: u32 = 14;

/// Identifier of a caption sentence, incrementing from 1 within a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SentenceId(pub u64);

impl SentenceId {
    /// Returns the next sequential sentence identifier.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for SentenceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// UTC timestamp in milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(pub i64);

impl Timestamp {
    /// Captures the current UTC wall-clock time as Unix epoch milliseconds.
    #[must_use]
    pub fn now_utc() -> Self {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        Self(millis)
    }

    /// Creates a timestamp from Unix epoch milliseconds.
    #[must_use]
    pub const fn from_millis(ms: i64) -> Self {
        Self(ms)
    }

    /// Returns the underlying Unix epoch milliseconds.
    #[must_use]
    pub const fn as_millis(self) -> i64 {
        self.0
    }

    /// Returns a new timestamp shifted by `delta_ms` milliseconds.
    #[must_use]
    pub const fn add_ms(self, delta_ms: i64) -> Self {
        Self(self.0.saturating_add(delta_ms))
    }

    /// Returns non-negative elapsed milliseconds since `earlier`.
    #[must_use]
    pub const fn saturating_elapsed_ms(self, earlier: Self) -> u64 {
        let diff = self.0.saturating_sub(earlier.0);
        if diff <= 0 {
            0
        } else {
            diff as u64
        }
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Cooperative shutdown token shared across threads.
#[derive(Debug, Clone, Default)]
pub struct StopToken {
    stopped: Arc<AtomicBool>,
}

impl StopToken {
    /// Creates a new un-stopped token.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals all clones of this token to stop.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    /// Returns `true` if [`StopToken::stop`] has been called.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

/// Cooperative cancellation token for in-flight requests.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Creates a new un-cancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals all clones of this token to cancel.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Returns `true` if [`CancelToken::cancel`] has been called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_token_propagates_across_clones() {
        let token = StopToken::new();
        let clone = token.clone();
        assert!(!token.is_stopped());
        assert!(!clone.is_stopped());

        clone.stop();
        assert!(token.is_stopped());
        assert!(clone.is_stopped());
    }

    #[test]
    fn cancel_token_propagates_across_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        assert!(!clone.is_cancelled());

        token.cancel();
        assert!(token.is_cancelled());
        assert!(clone.is_cancelled());
    }

    #[test]
    fn sentence_id_and_timestamp_helpers() {
        assert_eq!(SentenceId(1).next(), SentenceId(2));
        let t0 = Timestamp::from_millis(1_000);
        let t1 = t0.add_ms(250);
        assert_eq!(t1.as_millis(), 1_250);
        assert_eq!(t1.saturating_elapsed_ms(t0), 250);
        assert_eq!(t0.saturating_elapsed_ms(t1), 0);
    }

    #[test]
    fn contract_version_is_fourteen_and_speaker_and_clear_live_roundtrip() {
        assert_eq!(CONTRACT_VERSION, 14);

        let clear_cmd = UiCommand::ClearLive {
            keep_from: SentenceId(7),
        };
        let clear_json = serde_json::to_string(&clear_cmd).unwrap();
        assert_eq!(
            serde_json::from_str::<UiCommand>(&clear_json).unwrap(),
            clear_cmd
        );

        for (speaker, expected) in [
            (Speaker::Them, "\"them\""),
            (Speaker::Me, "\"me\""),
            (Speaker::Unknown, "\"unknown\""),
        ] {
            assert_eq!(serde_json::to_string(&speaker).unwrap(), expected);
            assert_eq!(serde_json::from_str::<Speaker>(expected).unwrap(), speaker);
        }

        let entry_none = LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(100),
            source: "hello".to_string(),
            translation: Some("안녕".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        };
        let json_none = serde_json::to_string(&entry_none).unwrap();
        assert!(!json_none.contains("speaker"));
        assert!(!json_none.contains("lang"));
        assert_eq!(
            serde_json::from_str::<LogEntry>(&json_none).unwrap(),
            entry_none
        );

        let entry_me = LogEntry {
            speaker: Some(Speaker::Me),
            ..entry_none
        };
        let json_me = serde_json::to_string(&entry_me).unwrap();
        assert!(json_me.contains("\"speaker\":\"me\""));
        assert_eq!(
            serde_json::from_str::<LogEntry>(&json_me).unwrap(),
            entry_me
        );
    }

    #[test]
    fn k2_log_entry_reads_legacy_json_without_lang_and_roundtrips_with_lang() {
        let legacy_json =
            r#"{"id":1,"at":100,"source":"hello","translation":"안녕","state":"Done"}"#;
        let parsed: LogEntry = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.lang, None);
        assert_eq!(parsed.speaker, None);

        let with_lang = LogEntry {
            lang: Some(Lang::ZhHans),
            ..parsed
        };
        let json = serde_json::to_string(&with_lang).unwrap();
        assert!(json.contains("\"lang\":\"zh-Hans\""));
        assert_eq!(serde_json::from_str::<LogEntry>(&json).unwrap(), with_lang);
    }

    #[test]
    fn say_compose_contract_types_roundtrip_and_default_translator_compose_delegates() {
        let id = ComposeId(1);
        assert_eq!(id.next(), ComposeId(2));
        assert_eq!(id.to_string(), "1");

        let cmd = UiCommand::Compose {
            id,
            text: "잠깐만 기다려 줘".to_string(),
        };
        let cmd_json = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<UiCommand>(&cmd_json).unwrap(), cmd);

        for state in [
            ComposeState::Translating,
            ComposeState::Done {
                text: "Hold on a sec.".to_string(),
                target: Lang::En,
            },
            ComposeState::Failed {
                message: "No API key.".to_string(),
            },
        ] {
            let upd = UiUpdate::Compose { id, state };
            let upd_json = serde_json::to_string(&upd).unwrap();
            assert_eq!(serde_json::from_str::<UiUpdate>(&upd_json).unwrap(), upd);
        }

        let req = ComposeRequest {
            text: "잠깐만".to_string(),
            context: vec!["Ready?".to_string()],
            source: Lang::Ko,
            target: Lang::En,
            prompt_context: None,
        };
        let req_json = serde_json::to_string(&req).unwrap();
        assert_eq!(
            serde_json::from_str::<ComposeRequest>(&req_json).unwrap(),
            req
        );

        struct FallbackTranslator;
        impl Translator for FallbackTranslator {
            fn translate(
                &self,
                req: &TranslateRequest,
                _cancel: &CancelToken,
            ) -> Result<TranslateOutput, LlmError> {
                assert_eq!(req.id, SentenceId(0));
                assert!(req.context.is_empty());
                assert_eq!(req.source, Some(Lang::Ko));
                assert_eq!(req.target, Lang::En);
                Ok(TranslateOutput {
                    text: format!("fallback:{}", req.text),
                    usage: Usage::default(),
                    latency_ms: 1,
                })
            }
        }

        let out = FallbackTranslator
            .compose(&req, &CancelToken::new())
            .expect("default compose delegates to translate");
        assert_eq!(out.text, "fallback:잠깐만");
    }

    #[test]
    fn m1_t1_prompt_context_contracts_roundtrip_and_omit_when_none() {
        let entry = GlossaryEntry {
            term: "Stackbite".to_string(),
            aliases: vec!["stack byte".to_string(), "stack bite".to_string()],
            note: Some("multi-agent workspace".to_string()),
        };
        let entry_json = serde_json::to_string(&entry).unwrap();
        assert_eq!(
            entry_json,
            r#"{"term":"Stackbite","aliases":["stack byte","stack bite"],"note":"multi-agent workspace"}"#
        );
        assert_eq!(
            serde_json::from_str::<GlossaryEntry>(&entry_json).unwrap(),
            entry
        );
        let bare: GlossaryEntry = serde_json::from_str(r#"{"term":"RTT"}"#).unwrap();
        assert!(bare.aliases.is_empty());
        assert_eq!(bare.note, None);
        assert_eq!(serde_json::to_string(&bare).unwrap(), r#"{"term":"RTT"}"#);

        let ctx = PromptContext {
            topic: Some("Release planning".to_string()),
            notes: vec!["Ship v0.12 on Friday".to_string()],
            glossary: vec![entry],
            background: Vec::new(),
        };
        let ctx_json = serde_json::to_string(&ctx).unwrap();
        assert_eq!(
            serde_json::from_str::<PromptContext>(&ctx_json).unwrap(),
            ctx
        );
        assert_eq!(
            serde_json::to_string(&PromptContext::default()).unwrap(),
            "{}"
        );

        assert!(PromptContext::default().is_empty());
        assert!(PromptContext {
            topic: Some("  ".to_string()),
            ..PromptContext::default()
        }
        .is_empty());
        assert!(!ctx.is_empty());
        assert!(!PromptContext {
            topic: Some("Release".to_string()),
            ..PromptContext::default()
        }
        .is_empty());
        assert!(!PromptContext {
            notes: vec!["n".to_string()],
            ..PromptContext::default()
        }
        .is_empty());
        assert!(!PromptContext {
            glossary: vec![bare],
            ..PromptContext::default()
        }
        .is_empty());

        let tx = TranslateRequest {
            id: SentenceId(3),
            text: "hello".to_string(),
            context: Vec::new(),
            source: None,
            target: Lang::Ko,
            prompt_context: None,
        };
        let tx_json = serde_json::to_string(&tx).unwrap();
        assert!(!tx_json.contains("prompt_context"));
        assert_eq!(
            serde_json::from_str::<TranslateRequest>(&tx_json).unwrap(),
            tx
        );
        let tx_ctx = TranslateRequest {
            prompt_context: Some(ctx.clone()),
            ..tx
        };
        let tx_ctx_json = serde_json::to_string(&tx_ctx).unwrap();
        assert!(tx_ctx_json.contains("prompt_context"));
        assert_eq!(
            serde_json::from_str::<TranslateRequest>(&tx_ctx_json).unwrap(),
            tx_ctx
        );

        let reply = ReplyRequest {
            lines: vec!["Ready?".to_string()],
            conversation: None,
            gloss: Lang::Ko,
            prompt_context: None,
        };
        let reply_json = serde_json::to_string(&reply).unwrap();
        assert!(!reply_json.contains("prompt_context"));
        assert_eq!(
            serde_json::from_str::<ReplyRequest>(&reply_json).unwrap(),
            reply
        );

        let compose = ComposeRequest {
            text: "Wait".to_string(),
            context: Vec::new(),
            source: Lang::Ko,
            target: Lang::En,
            prompt_context: None,
        };
        let compose_json = serde_json::to_string(&compose).unwrap();
        assert!(!compose_json.contains("prompt_context"));
        assert_eq!(
            serde_json::from_str::<ComposeRequest>(&compose_json).unwrap(),
            compose
        );
        let compose_ctx = ComposeRequest {
            prompt_context: Some(ctx),
            ..compose
        };
        assert_eq!(
            serde_json::from_str::<ComposeRequest>(&serde_json::to_string(&compose_ctx).unwrap())
                .unwrap(),
            compose_ctx
        );
    }

    #[test]
    fn keep_contract_types_roundtrip() {
        for range in [
            SaveRange::LastMinutes(10),
            SaveRange::SinceClear,
            SaveRange::Today,
            SaveRange::Between {
                from: Timestamp::from_millis(1_000),
                to: Timestamp::from_millis(2_000),
            },
        ] {
            let json = serde_json::to_string(&range).unwrap();
            assert_eq!(serde_json::from_str::<SaveRange>(&json).unwrap(), range);

            let cmd = UiCommand::SaveLive { range };
            let cmd_json = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<UiCommand>(&cmd_json).unwrap(), cmd);
        }

        let load_cmd = UiCommand::LoadOlderHistory {
            before: Timestamp::from_millis(5_000),
            limit: 300,
        };
        let load_json = serde_json::to_string(&load_cmd).unwrap();
        assert_eq!(
            serde_json::from_str::<UiCommand>(&load_json).unwrap(),
            load_cmd
        );

        let older_upd = UiUpdate::HistoryOlder {
            entries: vec![LogEntry {
                id: SentenceId(1),
                at: Timestamp::from_millis(4_000),
                source: "hello".to_string(),
                translation: Some("hi".to_string()),
                state: EntryState::Done,
                speaker: Some(Speaker::Them),
                lang: Some(Lang::En),
                speaker_label: None,
            }],
            reached_start: true,
        };
        let older_json = serde_json::to_string(&older_upd).unwrap();
        assert_eq!(
            serde_json::from_str::<UiUpdate>(&older_json).unwrap(),
            older_upd
        );

        let prev_upd = UiUpdate::PreviousNote(NotesView::default());
        let prev_json = serde_json::to_string(&prev_upd).unwrap();
        assert_eq!(
            serde_json::from_str::<UiUpdate>(&prev_json).unwrap(),
            prev_upd
        );

        for outcome in [
            SaveOutcome::Saved {
                path: "C:\\Saved\\Live.md".to_string(),
                lines: 12,
            },
            SaveOutcome::Empty,
            SaveOutcome::Failed {
                message: "disk full".to_string(),
            },
        ] {
            let outcome_json = serde_json::to_string(&outcome).unwrap();
            assert_eq!(
                serde_json::from_str::<SaveOutcome>(&outcome_json).unwrap(),
                outcome
            );

            let upd = UiUpdate::SaveResult(outcome);
            let upd_json = serde_json::to_string(&upd).unwrap();
            assert_eq!(serde_json::from_str::<UiUpdate>(&upd_json).unwrap(), upd);
        }
    }

    #[test]
    fn timeline_range_summary_contract_types_roundtrip() {
        let from = Timestamp::from_millis(1_764_424_920_000);
        let to = Timestamp::from_millis(1_764_426_900_000);

        for cmd in [
            UiCommand::RequestRangeSummary { from, to },
            UiCommand::SaveRangeSummary,
        ] {
            let json = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<UiCommand>(&json).unwrap(), cmd);
        }

        for state in [
            RangeSummaryState::Loading,
            RangeSummaryState::Writing("## Decisions\n- Ship timeline".to_string()),
            RangeSummaryState::Done {
                text: "## Decisions\n- Ship timeline".to_string(),
                at: Timestamp::from_millis(1_764_426_960_000),
            },
            RangeSummaryState::Failed("No saved captions in this range.".to_string()),
        ] {
            let state_json = serde_json::to_string(&state).unwrap();
            assert_eq!(
                serde_json::from_str::<RangeSummaryState>(&state_json).unwrap(),
                state
            );

            let view = RangeSummaryView {
                from,
                to,
                title: "Range 14:02\u{2013}14:35".to_string(),
                state,
            };
            let view_json = serde_json::to_string(&view).unwrap();
            assert_eq!(
                serde_json::from_str::<RangeSummaryView>(&view_json).unwrap(),
                view
            );

            let upd = UiUpdate::RangeSummary(view);
            let upd_json = serde_json::to_string(&upd).unwrap();
            assert_eq!(serde_json::from_str::<UiUpdate>(&upd_json).unwrap(), upd);
        }
    }

    #[test]
    fn m2_t1_prompt_context_background_roundtrips_omits_when_empty_and_counts_for_is_empty() {
        let ctx = PromptContext {
            topic: Some("Roadmap".to_string()),
            background: vec!["[RTT Roadmap] Ship M2 in v0.13.0".to_string()],
            ..PromptContext::default()
        };
        let json = serde_json::to_string(&ctx).unwrap();
        assert_eq!(
            json,
            r#"{"topic":"Roadmap","background":["[RTT Roadmap] Ship M2 in v0.13.0"]}"#
        );
        assert_eq!(serde_json::from_str::<PromptContext>(&json).unwrap(), ctx);

        // M1-shaped JSON without `background` still parses, and an empty one is omitted.
        let m1: PromptContext = serde_json::from_str(r#"{"topic":"Roadmap"}"#).unwrap();
        assert!(m1.background.is_empty());
        assert_eq!(
            serde_json::to_string(&m1).unwrap(),
            r#"{"topic":"Roadmap"}"#
        );

        assert!(!PromptContext {
            background: vec!["excerpt".to_string()],
            ..PromptContext::default()
        }
        .is_empty());

        assert_eq!(
            VaultGlossaryLoad::default(),
            VaultGlossaryLoad {
                entries: Vec::new(),
                notice: None,
            }
        );

        struct FixedVault;
        impl VaultContextSource for FixedVault {
            fn load_glossary(&self) -> VaultGlossaryLoad {
                VaultGlossaryLoad {
                    entries: vec![GlossaryEntry {
                        term: "Stackbite".to_string(),
                        aliases: Vec::new(),
                        note: None,
                    }],
                    notice: Some(
                        "Could not load Obsidian context for 'Work': vault_not_found".into(),
                    ),
                }
            }

            fn search_background(&self, terms: &[String]) -> Vec<String> {
                terms.iter().map(|t| format!("[{t}] excerpt")).collect()
            }
        }
        let source: Arc<dyn VaultContextSource> = Arc::new(FixedVault);
        let load = source.load_glossary();
        assert_eq!(load.entries[0].term, "Stackbite");
        assert!(load.notice.is_some());
        assert_eq!(
            source.search_background(&["RTT".to_string()]),
            vec!["[RTT] excerpt".to_string()]
        );
    }
}

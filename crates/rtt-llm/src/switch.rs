//! Hot-swappable LLM client wrapper implementing [`Translator`], [`ReplySuggester`],
//! and [`LlmAvailability`] (`onboard-plan` section 3.2).

use std::sync::{Arc, RwLock};

use rtt_core::{
    BriefOutput, BriefRequest, CancelToken, ComposeRequest, KeynoteOutput, KeynoteRequest,
    LlmAvailability, LlmError, NoteTaker, ReplyOutput, ReplyRequest, ReplySuggester, SummaryOutput,
    SummaryRequest, TranslateOutput, TranslateRequest, Translator,
};

use crate::OpenAiClient;

/// Hot-swappable translator/reply client.
///
/// Cloning the active [`OpenAiClient`] at call start guarantees in-flight requests finish on
/// the client they started with while subsequent requests immediately use the replaced client.
#[derive(Debug)]
pub struct LlmSwitch {
    inner: RwLock<Option<OpenAiClient>>,
}

impl LlmSwitch {
    /// Wraps an optional [`OpenAiClient`] in an [`Arc<LlmSwitch>`].
    #[must_use]
    pub fn new(client: Option<OpenAiClient>) -> Arc<Self> {
        Arc::new(Self {
            inner: RwLock::new(client),
        })
    }

    /// Atomically replaces the active [`OpenAiClient`].
    pub fn replace(&self, client: Option<OpenAiClient>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = client;
    }

    fn current(&self) -> Option<OpenAiClient> {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }
}

impl Translator for LlmSwitch {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.translate(req, cancel)
    }

    fn compose(
        &self,
        req: &ComposeRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.compose(req, cancel)
    }
}

impl ReplySuggester for LlmSwitch {
    fn suggest(
        &self,
        req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.suggest(req, on_delta, cancel)
    }
}

impl NoteTaker for LlmSwitch {
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.keynotes(req, cancel)
    }

    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.summarize(req, on_delta, cancel)
    }

    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        let Some(client) = self.current() else {
            return Err(LlmError::MissingKey);
        };
        client.brief(req)
    }
}

impl LlmAvailability for LlmSwitch {
    fn available(&self) -> bool {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(OpenAiClient::has_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiKey, KeySource};
    use rtt_core::{Config, Lang};

    #[test]
    fn nt1_llm_switch_note_taker_returns_missing_key_or_forwards_to_client() {
        let cancel = CancelToken::new();
        let kn_req = KeynoteRequest {
            existing: Vec::new(),
            lines: Vec::new(),
            target: Lang::Ko,
        };
        let sum_req = SummaryRequest {
            title: "RTT 2026-11-27 12:00".to_string(),
            keynotes: Vec::new(),
            lines: Vec::new(),
            truncated: false,
            target: Lang::Ko,
        };

        let brief_req = BriefRequest {
            title: "RTT 2026-11-27 12:00".to_string(),
            target: Lang::Ko,
            summary_markdown: "## Overview\nDone.".to_string(),
            keynotes: Vec::new(),
            lines: Vec::new(),
        };

        let empty = LlmSwitch::new(None);
        assert_eq!(empty.keynotes(&kn_req, &cancel), Err(LlmError::MissingKey));
        assert_eq!(
            empty.summarize(&sum_req, &mut |_| {}, &cancel),
            Err(LlmError::MissingKey)
        );
        assert_eq!(empty.brief(&brief_req), Err(LlmError::MissingKey));

        let key = ApiKey::new("sk-test-placeholder").expect("key");
        let client = OpenAiClient::new(&Config::default(), KeySource::Static(key));
        let wired = LlmSwitch::new(Some(client));
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert_eq!(
            wired.keynotes(&kn_req, &cancelled),
            Err(LlmError::Cancelled)
        );
        assert_eq!(
            wired.summarize(&sum_req, &mut |_| {}, &cancelled),
            Err(LlmError::Cancelled)
        );
    }
}

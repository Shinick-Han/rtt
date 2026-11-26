//! Hot-swappable LLM client wrapper implementing [`Translator`], [`ReplySuggester`],
//! and [`LlmAvailability`] (`onboard-plan` section 3.2).

use std::sync::{Arc, RwLock};

use rtt_core::{
    CancelToken, LlmAvailability, LlmError, ReplyOutput, ReplyRequest, ReplySuggester,
    TranslateOutput, TranslateRequest, Translator,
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

impl LlmAvailability for LlmSwitch {
    fn available(&self) -> bool {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(OpenAiClient::has_key)
    }
}

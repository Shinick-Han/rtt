//! Startup wiring for LLM services and missing-key degradation (T0.10).

use rtt_core::{Config, ReplySuggester, Translator, UiSink, UiUpdate};
use rtt_llm::{KeySource, OpenAiClient};

/// User-facing notice shown when no API key is configured (T0.10 / P11 / I-2 / E-2).
pub const MISSING_KEY_NOTICE: &str = rtt_pipeline::MISSING_KEY_NOTICE;

/// Constructed LLM services and key availability status.
pub struct LlmBootstrap {
    /// `true` when an API key was resolved and LLM calls are enabled.
    pub has_key: bool,
    /// Translator implementation (returns `LlmError::MissingKey` when `!has_key`).
    pub translator: Box<dyn Translator>,
    /// Reply suggester implementation (returns `LlmError::MissingKey` when `!has_key`).
    pub suggester: Box<dyn ReplySuggester>,
}

/// Builds the OpenAI translator and reply suggester services from `config` and `key_source`.
///
/// When no API key is configured, logs a warning and pushes [`MISSING_KEY_NOTICE`] to `ui_sink`
/// so translation and replies stay disabled while caption recording continues (T0.10).
pub fn build_llm_services(
    config: &Config,
    key_source: KeySource,
    ui_sink: &dyn UiSink,
) -> LlmBootstrap {
    let client = OpenAiClient::new(config, key_source);
    let has_key = client.has_key();

    if !has_key {
        log::warn!(
            target: "rtt_app::startup",
            "API key is not configured; translation and reply suggestions disabled"
        );
        ui_sink.send(UiUpdate::Notice(MISSING_KEY_NOTICE.to_string()));
    }

    let (translator, suggester) = client.into_services();
    LlmBootstrap {
        has_key,
        translator,
        suggester,
    }
}

#[cfg(test)]
mod tests {
    use rtt_core::{CancelToken, Lang, LlmError, ReplyRequest, SentenceId, TranslateRequest};
    use rtt_llm::ApiKey;
    use rtt_testkit::RecordingUiSink;

    use super::*;

    #[test]
    fn missing_key_emits_notice_and_disables_llm_calls() {
        let ui = RecordingUiSink::new();
        let boot = build_llm_services(&Config::default(), KeySource::Missing, &ui);

        assert!(!boot.has_key);
        assert_eq!(ui.notices(), vec![MISSING_KEY_NOTICE.to_string()]);

        let cancel = CancelToken::new();
        let t_err = boot
            .translator
            .translate(
                &TranslateRequest {
                    id: SentenceId(1),
                    text: "Hello.".to_string(),
                    context: Vec::new(),
                    source: Some(Lang::En),
                    target: Lang::Ko,
                    prompt_context: None,
                },
                &cancel,
            )
            .expect_err("expected MissingKey");
        assert_eq!(t_err, LlmError::MissingKey);

        let r_err = boot
            .suggester
            .suggest(
                &ReplyRequest {
                    lines: vec!["Hello.".to_string()],
                    conversation: Some(Lang::En),
                    gloss: Lang::Ko,
                    prompt_context: None,
                },
                &mut |_| {},
                &cancel,
            )
            .expect_err("expected MissingKey");
        assert_eq!(r_err, LlmError::MissingKey);
    }

    #[test]
    fn static_key_enables_llm_without_missing_key_notice() {
        let ui = RecordingUiSink::new();
        let key = ApiKey::new("sk-test-placeholder").expect("non-empty key");
        let boot = build_llm_services(&Config::default(), KeySource::Static(key), &ui);

        assert!(boot.has_key);
        assert!(ui.notices().is_empty());
    }
}

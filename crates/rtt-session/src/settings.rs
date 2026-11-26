//! Asynchronous settings controller implementing [`SettingsBackend`] (`onboard-plan` 3.3, 3.4).
//!
//! M0 provides the struct, constructor wiring (`LlmSwitch`, `KeyStore`, `data_dir`), and a
//! placeholder implementation that only emits [`SettingsUpdate::Status`]. M1 implements the
//! background worker thread, model listing/probing, atomic persistence, and rollback (4.4 SC-1..SC-5).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rtt_core::Config;
use rtt_llm::{KeySource, KeyStore, LlmSwitch};
use rtt_session_core::{KeyHint, SettingsBackend, SettingsCommand, SettingsStatus, SettingsUpdate};

/// Non-blocking settings controller holding the shared [`LlmSwitch`], [`KeyStore`], and `data_dir`.
pub struct SettingsController {
    data_dir: PathBuf,
    config: Config,
    key_store: Arc<dyn KeyStore>,
    key_source: KeySource,
    llm_switch: Arc<LlmSwitch>,
    key_hint: Option<KeyHint>,
    pending_updates: Vec<SettingsUpdate>,
}

impl SettingsController {
    /// Creates a new [`SettingsController`] wired to the shared runtime components.
    ///
    /// Constructed by the TUI runner before `AssembledRuntime::start_gated` so first-run
    /// onboarding steps can configure keys and models prior to starting the pipeline.
    #[must_use]
    pub fn new(
        data_dir: PathBuf,
        config: Config,
        key_store: Arc<dyn KeyStore>,
        key_source: KeySource,
        llm_switch: Arc<LlmSwitch>,
        initial_key: Option<KeyHint>,
    ) -> Self {
        Self {
            data_dir,
            config,
            key_store,
            key_source,
            llm_switch,
            key_hint: initial_key,
            pending_updates: Vec::new(),
        }
    }

    /// Returns the data directory containing `config.json`.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Returns the shared [`KeyStore`].
    #[must_use]
    pub fn key_store(&self) -> &Arc<dyn KeyStore> {
        &self.key_store
    }

    /// Returns the fallback environment [`KeySource`].
    #[must_use]
    pub fn key_source(&self) -> &KeySource {
        &self.key_source
    }

    /// Returns the shared [`LlmSwitch`].
    #[must_use]
    pub fn llm_switch(&self) -> &Arc<LlmSwitch> {
        &self.llm_switch
    }
}

impl SettingsBackend for SettingsController {
    fn send(&mut self, _cmd: SettingsCommand) {
        // M0 placeholder: emit current Status only.
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn poll(&mut self) -> Vec<SettingsUpdate> {
        std::mem::take(&mut self.pending_updates)
    }

    fn status(&self) -> SettingsStatus {
        SettingsStatus {
            provider: self.config.provider,
            base_url: self.config.effective_api_base(),
            key: self.key_hint.clone(),
            translate_model: self.config.translate_model.clone(),
            reply_model: self.config.reply_model.clone(),
        }
    }
}

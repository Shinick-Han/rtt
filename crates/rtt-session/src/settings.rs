//! Asynchronous settings controller implementing [`SettingsBackend`] (`onboard-plan` 3.3, 4.4).
//!
//! Runs all catalog listing and model probing off the caller's thread on one dedicated worker
//! thread (SC-1), discards stale results when a newer `SubmitKey` arrives, keeps pending keys in
//! memory until `Apply` (SC-2), persists `config.json` + `KeyStore` + `LlmSwitch` atomically with
//! rollback on failure (SC-3), supports `RemoveKey` with C-9 fallback (SC-4), and preserves the
//! active model suggestion when replacing a key on the same provider (SC-5).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use rtt_core::{Config, KeyOrigin, Lang, ModelInfo, ModelPurpose, Provider};
use rtt_llm::catalog::{
    list_models, probe_model, validate_base_url, CatalogError, ModelCatalog, Probe,
};
use rtt_llm::{resolve_key, ApiKey, KeySource, KeyStore, LlmSwitch, OpenAiClient, StoredKey};
use rtt_session_core::{
    KeyHint, SettingsBackend, SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate,
};
use serde_json::Value;

static ROLLBACK_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Injectable catalog/probe operations for deterministic [`SettingsController`] testing.
pub trait CatalogOps: Send + Sync {
    /// Lists available models for `provider`/`base` using `key`.
    fn list_models(
        &self,
        provider: Provider,
        base: &str,
        key: &ApiKey,
    ) -> Result<ModelCatalog, CatalogError>;

    /// Probes `model` for `purpose` using `key`.
    fn probe_model(
        &self,
        provider: Provider,
        base: &str,
        key: &ApiKey,
        model: &str,
        purpose: ModelPurpose,
        target: Lang,
    ) -> Result<Probe, CatalogError>;
}

/// Production [`CatalogOps`] delegating directly to [`rtt_llm::catalog`].
#[derive(Debug, Default, Clone, Copy)]
pub struct RealCatalogOps;

impl CatalogOps for RealCatalogOps {
    fn list_models(
        &self,
        provider: Provider,
        base: &str,
        key: &ApiKey,
    ) -> Result<ModelCatalog, CatalogError> {
        list_models(provider, base, key)
    }

    fn probe_model(
        &self,
        provider: Provider,
        base: &str,
        key: &ApiKey,
        model: &str,
        purpose: ModelPurpose,
        target: Lang,
    ) -> Result<Probe, CatalogError> {
        probe_model(provider, base, key, model, purpose, target)
    }
}

enum WorkerJob {
    List {
        generation: u64,
        provider: Provider,
        base_url: String,
        key: ApiKey,
        last4: String,
        pending: bool,
    },
    Probe {
        generation: u64,
        provider: Provider,
        base_url: String,
        key: ApiKey,
        model: String,
        purpose: ModelPurpose,
        target: Lang,
    },
}

enum WorkerEvent {
    Listed {
        generation: u64,
        provider: Provider,
        last4: String,
        pending: bool,
        catalog: ModelCatalog,
    },
    Probed {
        generation: u64,
        purpose: ModelPurpose,
        model: String,
        probe: Probe,
    },
    Failed {
        generation: u64,
        task: SettingsTask,
        reason: String,
    },
}

struct PendingDraft {
    provider: Provider,
    base_url: String,
    key: ApiKey,
}

#[derive(Default)]
struct ModelDraft {
    chosen_translate: Option<String>,
    probed_translate: Option<(String, BTreeMap<String, Value>)>,
    chosen_reply: Option<String>,
    probed_reply: Option<(String, BTreeMap<String, Value>)>,
    last_catalog: Option<ModelCatalog>,
}

/// Non-blocking settings controller holding the shared [`LlmSwitch`], [`KeyStore`], and `data_dir`.
pub struct SettingsController {
    data_dir: PathBuf,
    config: Config,
    key_store: Arc<dyn KeyStore>,
    key_source: KeySource,
    llm_switch: Arc<LlmSwitch>,
    key_hint: Option<KeyHint>,
    active_key: Option<ApiKey>,
    target_lang: Lang,

    generation: Arc<AtomicU64>,
    pending: Option<PendingDraft>,
    models: ModelDraft,
    pending_updates: Vec<SettingsUpdate>,

    job_tx: Option<Sender<WorkerJob>>,
    event_rx: Receiver<WorkerEvent>,
    worker: Option<JoinHandle<()>>,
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
        Self::with_catalog_ops(
            data_dir,
            config,
            key_store,
            key_source,
            llm_switch,
            initial_key,
            Arc::new(RealCatalogOps),
        )
    }

    /// Creates a [`SettingsController`] with injectable [`CatalogOps`] for offline unit tests.
    #[must_use]
    pub fn with_catalog_ops(
        data_dir: PathBuf,
        config: Config,
        key_store: Arc<dyn KeyStore>,
        key_source: KeySource,
        llm_switch: Arc<LlmSwitch>,
        initial_key: Option<KeyHint>,
        catalog_ops: Arc<dyn CatalogOps>,
    ) -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();
        let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();

        let worker_gen = Arc::clone(&generation);
        let worker = thread::Builder::new()
            .name("rtt-settings-worker".to_string())
            .spawn(move || {
                run_worker_loop(job_rx, event_tx, worker_gen, catalog_ops);
            })
            .ok();

        Self {
            data_dir,
            config,
            key_store,
            key_source,
            llm_switch,
            key_hint: initial_key,
            active_key: None,
            target_lang: Lang::Ko,
            generation,
            pending: None,
            models: ModelDraft::default(),
            pending_updates: Vec::new(),
            job_tx: Some(job_tx),
            event_rx,
            worker,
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

    fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn bump_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn resolve_active_key(&mut self) -> Option<ApiKey> {
        if let Some(ref k) = self.active_key {
            return Some(k.clone());
        }
        let resolved = resolve_key(self.key_store.as_ref(), &self.key_source, &self.config);
        self.active_key = resolved.key.clone();
        resolved.key
    }

    fn handle_submit_key(
        &mut self,
        key: rtt_core::SecretText,
        explicit_provider: Option<Provider>,
        explicit_base_url: Option<String>,
    ) {
        let gen = self.bump_generation();
        self.pending = None;
        self.models = ModelDraft::default();

        // C-7: Determine provider locally without probing multiple servers.
        let Some(provider) = explicit_provider.or_else(|| Provider::detect(key.expose())) else {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::Listing,
                reason: "Could not detect provider. Select a provider.".to_string(),
            });
            return;
        };

        let raw_base = match provider.base_url() {
            Some(preset) => preset.to_string(),
            None => explicit_base_url.unwrap_or_default(),
        };

        let base_url = match validate_base_url(&raw_base) {
            Ok(valid) => valid,
            Err(err) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Listing,
                    reason: err.to_string(),
                });
                return;
            }
        };

        let last4 = key.last4();
        let api_key = ApiKey::from_secret(&key);
        self.pending = Some(PendingDraft {
            provider,
            base_url: base_url.clone(),
            key: api_key.clone(),
        });

        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::Listing));

        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::List {
                generation: gen,
                provider,
                base_url,
                key: api_key,
                last4,
                pending: true,
            });
        }
    }

    fn handle_choose(&mut self, purpose: ModelPurpose, model: String) {
        let (provider, base_url, key) = if let Some(ref draft) = self.pending {
            (draft.provider, draft.base_url.clone(), draft.key.clone())
        } else {
            let Some(active_key) = self.resolve_active_key() else {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Probing(purpose),
                    reason: "Enter an API key first.".to_string(),
                });
                return;
            };
            (
                self.config.provider,
                self.config.effective_api_base(),
                active_key,
            )
        };

        match purpose {
            ModelPurpose::Translate => {
                self.models.chosen_translate = Some(model.clone());
                self.models.probed_translate = None;
            }
            ModelPurpose::Reply => {
                self.models.chosen_reply = Some(model.clone());
                self.models.probed_reply = None;
            }
        }

        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::Probing(purpose)));

        let gen = self.current_generation();
        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::Probe {
                generation: gen,
                provider,
                base_url,
                key,
                model,
                purpose,
                target: self.target_lang,
            });
        }
    }

    fn handle_apply(&mut self) {
        // SC-3: Every chosen model must have passed its probe, and at least one probe must exist
        // (unless we're preserving a model on the same provider — wait: any chosen/pending edit
        // requires probe confirmation).
        let translate_pending_unprobed =
            match (&self.models.chosen_translate, &self.models.probed_translate) {
                (Some(chosen), Some((probed, _))) => chosen != probed,
                (Some(_), None) => true,
                (None, _) => false,
            };
        let reply_pending_unprobed = match (&self.models.chosen_reply, &self.models.probed_reply) {
            (Some(chosen), Some((probed, _))) => chosen != probed,
            (Some(_), None) => true,
            (None, _) => false,
        };

        if translate_pending_unprobed
            || reply_pending_unprobed
            || (self.models.probed_translate.is_none() && self.models.probed_reply.is_none())
        {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason: "Pass the model test first.".to_string(),
            });
            return;
        }

        let target_provider = self
            .pending
            .as_ref()
            .map_or(self.config.provider, |d| d.provider);
        let target_base_url = self
            .pending
            .as_ref()
            .map_or_else(|| self.config.effective_api_base(), |d| d.base_url.clone());

        let (next_translate_model, next_translate_extra) = match &self.models.probed_translate {
            Some((m, extra)) => (m.clone(), extra.clone()),
            None => (
                self.config.translate_model.clone(),
                self.config.translate_extra.clone(),
            ),
        };
        let (next_reply_model, next_reply_extra) = match &self.models.probed_reply {
            Some((m, extra)) => (m.clone(), extra.clone()),
            None => (
                self.config.reply_model.clone(),
                self.config.reply_extra.clone(),
            ),
        };

        // Step 1 (SC-3): Snapshot current config.json bytes for exact rollback on failure.
        let config_path = self.data_dir.join("config.json");
        let previous_bytes = match fs::read(&config_path) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Applying,
                    reason: format!("Could not read config file: {err}"),
                });
                return;
            }
        };

        // Step 2 (F-2): Write provider, translate_model/extra, reply_model/extra,
        // api_base (Custom), prices.<model> (OpenRouter). NEVER write any key value!
        let mut owned_updates: Vec<(String, Value)> = vec![
            (
                "provider".to_string(),
                Value::String(target_provider.code().to_string()),
            ),
            (
                "translate_model".to_string(),
                Value::String(next_translate_model.clone()),
            ),
            (
                "translate_extra".to_string(),
                Value::Object(
                    next_translate_extra
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
            ),
            (
                "reply_model".to_string(),
                Value::String(next_reply_model.clone()),
            ),
            (
                "reply_extra".to_string(),
                Value::Object(
                    next_reply_extra
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
            ),
        ];

        if target_provider == Provider::Custom {
            owned_updates.push((
                "api_base".to_string(),
                Value::String(target_base_url.clone()),
            ));
        }

        let mut updated_prices = self.config.prices.clone();
        if target_provider == Provider::OpenRouter {
            if let Some(ref catalog) = self.models.last_catalog {
                for model_id in [&next_translate_model, &next_reply_model] {
                    if let Some(price) = catalog
                        .chat
                        .iter()
                        .find(|m| m.id == *model_id)
                        .and_then(|m| m.price)
                    {
                        updated_prices.insert(model_id.clone(), price);
                        if let Ok(val) = serde_json::to_value(price) {
                            owned_updates.push((format!("prices.{model_id}"), val));
                        }
                    }
                }
            }
        }

        let update_refs: Vec<(&str, Value)> = owned_updates
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();

        if let Err(err) = rtt_store::update_config_keys(&self.data_dir, &update_refs) {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason: format!("Could not save settings: {err}"),
            });
            return;
        }

        // Step 3 (SC-3): Save pending key to KeyStore; rollback config.json on failure.
        let (next_key, next_hint) = if let Some(ref draft) = self.pending {
            let stored = StoredKey {
                provider: draft.provider,
                key: draft.key.clone(),
            };
            if let Err(err) = self.key_store.save(&stored) {
                rollback_config_file(&self.data_dir, previous_bytes.as_deref());
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Applying,
                    reason: err.to_string(),
                });
                return;
            }
            (
                Some(draft.key.clone()),
                Some(KeyHint {
                    provider: draft.provider,
                    last4: draft.key.last4(),
                    origin: KeyOrigin::Stored,
                }),
            )
        } else {
            let existing_key = self.resolve_active_key();
            (existing_key, self.key_hint.clone())
        };

        // Step 4 (SC-3): Update in-memory config, swap live LlmSwitch client, emit Applied.
        self.config.provider = target_provider;
        if target_provider == Provider::Custom {
            self.config.api_base = target_base_url;
        }
        self.config.translate_model = next_translate_model;
        self.config.translate_extra = next_translate_extra;
        self.config.reply_model = next_reply_model;
        self.config.reply_extra = next_reply_extra;
        self.config.prices = updated_prices;

        self.active_key = next_key.clone();
        self.key_hint = next_hint;

        let new_client = next_key.map(|k| OpenAiClient::new(&self.config, KeySource::Static(k)));
        self.llm_switch.replace(new_client);

        self.pending = None;
        self.models = ModelDraft::default();

        self.pending_updates
            .push(SettingsUpdate::Applied(self.status()));
    }

    fn handle_cancel(&mut self) {
        let _ = self.bump_generation();
        self.pending = None;
        self.models = ModelDraft::default();
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_remove_key(&mut self) {
        let _ = self.bump_generation();
        self.pending = None;
        self.models = ModelDraft::default();

        if let Err(err) = self.key_store.delete() {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::Removing,
                reason: err.to_string(),
            });
            return;
        }

        // SC-4: Re-resolve key using C-9 order (falls back to OPENAI_API_KEY if OpenAI).
        let resolved = resolve_key(self.key_store.as_ref(), &self.key_source, &self.config);
        self.active_key = resolved.key.clone();
        self.key_hint = match (&resolved.key, resolved.origin) {
            (Some(k), Some(origin)) => Some(KeyHint {
                provider: self.config.provider,
                last4: k.last4(),
                origin,
            }),
            _ => None,
        };

        let new_client = resolved
            .key
            .map(|k| OpenAiClient::new(&self.config, KeySource::Static(k)));
        self.llm_switch.replace(new_client);

        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_refresh(&mut self) {
        let Some(active_key) = self.resolve_active_key() else {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::Listing,
                reason: "No active API key.".to_string(),
            });
            return;
        };

        let gen = self.bump_generation();
        self.pending = None;
        self.models = ModelDraft::default();

        let provider = self.config.provider;
        let base_url = self.config.effective_api_base();
        let last4 = active_key.last4();

        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::Listing));

        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::List {
                generation: gen,
                provider,
                base_url,
                key: active_key,
                last4,
                pending: false,
            });
        }
    }

    fn apply_same_provider_model_preference(&self, provider: Provider, chat: &mut [ModelInfo]) {
        // SC-5: When replacing a key for the same provider, keep the currently configured model
        // as the suggested choice if it exists in the new catalog; otherwise keep C-3's suggestion.
        if provider != self.config.provider {
            return;
        }
        if let Some(pos) = chat
            .iter()
            .position(|m| m.id == self.config.translate_model)
        {
            for m in chat.iter_mut() {
                m.suggested = false;
            }
            chat[pos].suggested = true;
            chat.sort_by(|a, b| b.suggested.cmp(&a.suggested).then_with(|| a.id.cmp(&b.id)));
        }
    }
}

impl SettingsBackend for SettingsController {
    fn send(&mut self, cmd: SettingsCommand) {
        match cmd {
            SettingsCommand::SubmitKey {
                key,
                provider,
                base_url,
            } => self.handle_submit_key(key, provider, base_url),
            SettingsCommand::Choose { purpose, model } => self.handle_choose(purpose, model),
            SettingsCommand::Apply => self.handle_apply(),
            SettingsCommand::Cancel => self.handle_cancel(),
            SettingsCommand::RemoveKey => self.handle_remove_key(),
            SettingsCommand::Refresh => self.handle_refresh(),
        }
    }

    fn poll(&mut self) -> Vec<SettingsUpdate> {
        let current_gen = self.current_generation();
        while let Ok(evt) = self.event_rx.try_recv() {
            match evt {
                WorkerEvent::Listed {
                    generation,
                    provider,
                    last4,
                    pending,
                    mut catalog,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    self.apply_same_provider_model_preference(provider, &mut catalog.chat);
                    let chat = catalog.chat.clone();
                    let speech = catalog.speech.clone();
                    self.models.last_catalog = Some(catalog);
                    self.pending_updates.push(SettingsUpdate::Models {
                        provider,
                        last4,
                        pending,
                        chat,
                        speech,
                    });
                }
                WorkerEvent::Probed {
                    generation,
                    purpose,
                    model,
                    probe,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    let matches_choice = match purpose {
                        ModelPurpose::Translate => {
                            self.models.chosen_translate.as_deref() == Some(model.as_str())
                        }
                        ModelPurpose::Reply => {
                            self.models.chosen_reply.as_deref() == Some(model.as_str())
                        }
                    };
                    if !matches_choice {
                        continue;
                    }
                    match purpose {
                        ModelPurpose::Translate => {
                            self.models.probed_translate = Some((model.clone(), probe.extra));
                        }
                        ModelPurpose::Reply => {
                            self.models.probed_reply = Some((model.clone(), probe.extra));
                        }
                    }
                    self.pending_updates.push(SettingsUpdate::Probed {
                        purpose,
                        model,
                        latency_ms: probe.latency_ms,
                    });
                }
                WorkerEvent::Failed {
                    generation,
                    task,
                    reason,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    self.pending_updates
                        .push(SettingsUpdate::Failed { task, reason });
                }
            }
        }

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

impl Drop for SettingsController {
    fn drop(&mut self) {
        let _ = self.bump_generation();
        self.job_tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_worker_loop(
    job_rx: Receiver<WorkerJob>,
    event_tx: Sender<WorkerEvent>,
    generation: Arc<AtomicU64>,
    ops: Arc<dyn CatalogOps>,
) {
    while let Ok(job) = job_rx.recv() {
        match job {
            WorkerJob::List {
                generation: job_gen,
                provider,
                base_url,
                key,
                last4,
                pending,
            } => {
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let result = ops.list_models(provider, &base_url, &key);
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let evt = match result {
                    Ok(catalog) => WorkerEvent::Listed {
                        generation: job_gen,
                        provider,
                        last4,
                        pending,
                        catalog,
                    },
                    Err(err) => WorkerEvent::Failed {
                        generation: job_gen,
                        task: SettingsTask::Listing,
                        reason: err.to_string(),
                    },
                };
                let _ = event_tx.send(evt);
            }
            WorkerJob::Probe {
                generation: job_gen,
                provider,
                base_url,
                key,
                model,
                purpose,
                target,
            } => {
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let result = ops.probe_model(provider, &base_url, &key, &model, purpose, target);
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let evt = match result {
                    Ok(probe) => WorkerEvent::Probed {
                        generation: job_gen,
                        purpose,
                        model,
                        probe,
                    },
                    Err(err) => WorkerEvent::Failed {
                        generation: job_gen,
                        task: SettingsTask::Probing(purpose),
                        reason: err.to_string(),
                    },
                };
                let _ = event_tx.send(evt);
            }
        }
    }
}

fn rollback_config_file(data_dir: &Path, previous_bytes: Option<&[u8]>) {
    let final_path = data_dir.join("config.json");
    match previous_bytes {
        Some(bytes) => {
            let seq = ROLLBACK_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp_path =
                data_dir.join(format!("config.json.rollback.{}.{seq}", std::process::id()));
            let write_ok = (|| -> std::io::Result<()> {
                let mut f = File::create(&tmp_path)?;
                f.write_all(bytes)?;
                f.sync_all()?;
                Ok(())
            })()
            .is_ok();
            if write_ok {
                if fs::rename(&tmp_path, &final_path).is_err() {
                    let _ = fs::remove_file(&tmp_path);
                }
            } else {
                let _ = fs::remove_file(&tmp_path);
            }
        }
        None => {
            let _ = fs::remove_file(&final_path);
        }
    }
}

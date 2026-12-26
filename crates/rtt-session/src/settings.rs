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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use rtt_core::{
    CancelToken, CliAgentKind, CliSessionLister, CliSessionPage, CoachTab, Config, Destination,
    DestinationLister, KeyOrigin, Lang, ModelInfo, ModelPurpose, NotesExport, NullReviewTrigger,
    Price, PriceTable, Provider, ReplyBackend, ReviewDatabase, ReviewDbLister, ReviewTrigger,
    SecretText, SharedNotesSettings, SharedPriceTable, SharedReplyBackend,
};
use rtt_llm::catalog::{
    fetch_public_prices, list_models, lookup_public_price, probe_model, supports_public_prices,
    validate_base_url, CatalogError, ModelCatalog, Probe,
};
use rtt_llm::{resolve_key, ApiKey, KeySource, KeyStore, LlmSwitch, OpenAiClient, StoredKey};
use rtt_session_core::{
    KeyHint, SettingsBackend, SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate,
    SharedSonioxKey, SonioxKeyHint, SonioxKeyStore,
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

    /// Fetches the public OpenRouter price catalog without credentials (`price-plan` P-2).
    fn fetch_public_prices(&self) -> Result<PriceTable, CatalogError> {
        Ok(PriceTable::new())
    }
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

    fn fetch_public_prices(&self) -> Result<PriceTable, CatalogError> {
        fetch_public_prices()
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
    BackfillPrices,
    ListCliSessions {
        generation: u64,
        lister: Arc<dyn CliSessionLister>,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
        cancel: CancelToken,
    },
    ListDestinations {
        generation: u64,
        lister: Arc<dyn DestinationLister>,
    },
    ListReviewDatabases {
        generation: u64,
        lister: Arc<dyn ReviewDbLister>,
    },
}

enum WorkerEvent {
    Listed {
        generation: u64,
        provider: Provider,
        last4: String,
        pending: bool,
        catalog: ModelCatalog,
        public_prices: Option<PriceTable>,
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
    BackfillReady(PriceTable),
    CliSessions {
        generation: u64,
        page: CliSessionPage,
    },
    Destinations {
        generation: u64,
        items: Vec<Destination>,
        problems: Vec<String>,
    },
    ReviewDatabases {
        generation: u64,
        items: Vec<ReviewDatabase>,
        problems: Vec<String>,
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
    chosen_notes: Option<String>,
    probed_notes: Option<(String, BTreeMap<String, Value>)>,
    raw_provider_prices: BTreeMap<String, Price>,
}

struct ApplyPlan {
    target_provider: Provider,
    target_base_url: String,
    next_translate_model: String,
    next_translate_extra: BTreeMap<String, Value>,
    next_reply_model: String,
    next_reply_extra: BTreeMap<String, Value>,
    next_notes: Option<(String, BTreeMap<String, Value>)>,
}

struct EmptyCliSessionLister;

impl CliSessionLister for EmptyCliSessionLister {
    fn list_page(
        &self,
        tab: CoachTab,
        offset: usize,
        _limit: usize,
        refresh: bool,
        _: &CancelToken,
    ) -> CliSessionPage {
        CliSessionPage {
            tab,
            offset: if refresh { 0 } else { offset },
            next_offset: 0,
            items: Vec::new(),
            total: 0,
            has_more: false,
            problems: Vec::new(),
            seat_tags: (tab == CoachTab::Seats).then(Vec::new),
        }
    }
}

struct EmptyDestinationLister;

impl DestinationLister for EmptyDestinationLister {
    fn list(&self) -> (Vec<Destination>, Vec<String>) {
        (Vec::new(), Vec::new())
    }
}

struct EmptyReviewDbLister;

impl ReviewDbLister for EmptyReviewDbLister {
    fn list(&self) -> (Vec<ReviewDatabase>, Vec<String>) {
        (Vec::new(), Vec::new())
    }
}

/// Non-blocking settings controller holding the shared [`LlmSwitch`], [`KeyStore`], and `data_dir`.
pub struct SettingsController {
    data_dir: PathBuf,
    config: Config,
    key_store: Arc<dyn KeyStore>,
    key_source: KeySource,
    llm_switch: Arc<LlmSwitch>,
    shared_prices: SharedPriceTable,
    notes_settings: SharedNotesSettings,
    reply_backend: SharedReplyBackend,
    cli_session_lister: Arc<dyn CliSessionLister>,
    discovery: Option<CancelToken>,
    destination_lister: Arc<dyn DestinationLister>,
    review_db_lister: Arc<dyn ReviewDbLister>,
    review_trigger: Arc<dyn ReviewTrigger>,
    public_prices_cache: Arc<Mutex<Option<PriceTable>>>,
    backfill_started: bool,
    key_hint: Option<KeyHint>,
    active_key: Option<ApiKey>,
    target_lang: Lang,
    soniox_store: Option<Arc<dyn SonioxKeyStore>>,
    shared_soniox_key: SharedSonioxKey,
    soniox_key_hint: Option<SonioxKeyHint>,
    soniox_native_flag: Arc<AtomicBool>,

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
        let public_prices_cache: Arc<Mutex<Option<PriceTable>>> = Arc::new(Mutex::new(None));
        let shared_prices = SharedPriceTable::new(config.prices.clone());
        let notes_settings = SharedNotesSettings::new(config.notes_settings());
        let destination_lister: Arc<dyn DestinationLister> = Arc::new(EmptyDestinationLister);
        let review_db_lister: Arc<dyn ReviewDbLister> = Arc::new(EmptyReviewDbLister);
        let review_trigger: Arc<dyn ReviewTrigger> = Arc::new(NullReviewTrigger);
        let soniox_native_flag = Arc::new(AtomicBool::new(config.soniox_native_translate));
        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();
        let (event_tx, event_rx) = mpsc::channel::<WorkerEvent>();

        let worker_gen = Arc::clone(&generation);
        let worker_cache = Arc::clone(&public_prices_cache);
        let worker = thread::Builder::new()
            .name("rtt-settings-worker".to_string())
            .spawn(move || {
                run_worker_loop(job_rx, event_tx, worker_gen, worker_cache, catalog_ops);
            })
            .ok();

        Self {
            data_dir,
            reply_backend: SharedReplyBackend::new(config.reply_backend.clone()),
            cli_session_lister: Arc::new(EmptyCliSessionLister),
            discovery: None,
            config,
            key_store,
            key_source,
            llm_switch,
            shared_prices,
            notes_settings,
            destination_lister,
            review_db_lister,
            review_trigger,
            public_prices_cache,
            backfill_started: false,
            key_hint: initial_key,
            active_key: None,
            target_lang: Lang::Ko,
            soniox_store: None,
            shared_soniox_key: SharedSonioxKey::default(),
            soniox_key_hint: None,
            soniox_native_flag,
            generation,
            pending: None,
            models: ModelDraft::default(),
            pending_updates: Vec::new(),
            job_tx: Some(job_tx),
            event_rx,
            worker,
        }
    }

    /// Shares the active coach, including any one-shot startup selection.
    #[must_use]
    pub fn with_reply_backend(mut self, backend: SharedReplyBackend) -> Self {
        self.reply_backend = backend;
        self
    }

    /// Attaches local CLI discovery to the settings worker.
    #[must_use]
    pub fn with_cli_session_lister(mut self, lister: Arc<dyn CliSessionLister>) -> Self {
        self.cli_session_lister = lister;
        self
    }

    /// Attaches a shared live [`SharedPriceTable`] updated immediately on `Apply` and startup
    /// price backfill (`price-plan` P-8).
    #[must_use]
    pub fn with_shared_prices(mut self, shared_prices: SharedPriceTable) -> Self {
        self.shared_prices = shared_prices;
        self
    }

    /// Attaches the shared live [`SharedNotesSettings`] updated by `SetNotesEnabled` and `SetExport`
    /// (`notes-plan` 4.6).
    #[must_use]
    pub fn with_notes_settings(mut self, notes_settings: SharedNotesSettings) -> Self {
        self.notes_settings = notes_settings;
        self
    }

    /// Attaches the [`DestinationLister`] (typically [`rtt_notes::NotesService`]) used by
    /// `ListDestinations` (`notes-plan` 4.6).
    #[must_use]
    pub fn with_destination_lister(mut self, lister: Arc<dyn DestinationLister>) -> Self {
        self.destination_lister = lister;
        self
    }

    /// Attaches the [`ReviewDbLister`] (typically [`rtt_notes::NotesService`]) used by
    /// `ListReviewDatabases` (`review-plan` 4.3).
    #[must_use]
    pub fn with_review_db_lister(mut self, lister: Arc<dyn ReviewDbLister>) -> Self {
        self.review_db_lister = lister;
        self
    }

    /// Attaches the [`ReviewTrigger`] (typically [`rtt_notes::NotesService`]) used by
    /// `CheckReviews` (`review-plan` 4.3).
    #[must_use]
    pub fn with_review_trigger(mut self, trigger: Arc<dyn ReviewTrigger>) -> Self {
        self.review_trigger = trigger;
        self
    }

    /// Attaches the Soniox key store, the key shared with running caption streams, and the hint
    /// for the key resolved at startup.
    #[must_use]
    pub fn with_soniox_key_store(
        mut self,
        store: Arc<dyn SonioxKeyStore>,
        shared: SharedSonioxKey,
        initial_hint: Option<SonioxKeyHint>,
    ) -> Self {
        self.soniox_store = Some(store);
        self.shared_soniox_key = shared;
        self.soniox_key_hint = initial_hint;
        self
    }

    /// Attaches the live flag updated by `SetSonioxNativeTranslate`.
    #[must_use]
    pub fn with_soniox_native_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.soniox_native_flag = flag;
        self
    }

    /// Starts a one-time non-blocking background fetch of the public OpenRouter price catalog
    /// when an API key is present, the provider is OpenAI/Gemini/Anthropic, and either the
    /// translation or reply model lacks a price in P-1 steps 1..3 (`price-plan` P-7).
    pub fn start_price_backfill(&mut self) {
        if self.backfill_started {
            return;
        }
        let has_key = self.key_hint.is_some() || self.resolve_active_key().is_some();
        if !has_key || !supports_public_prices(self.config.provider) {
            return;
        }

        let default_prices = PriceTable::with_defaults();
        let has_local_price = |model_id: &str| {
            self.config.prices.get(model_id).is_some() || default_prices.get(model_id).is_some()
        };
        let notes_model = self.config.notes_model.trim();
        if has_local_price(&self.config.translate_model)
            && has_local_price(&self.config.reply_model)
            && (notes_model.is_empty() || has_local_price(notes_model))
        {
            return;
        }

        self.backfill_started = true;
        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::BackfillPrices);
        }
    }

    fn cached_public_prices(&self) -> Option<PriceTable> {
        self.public_prices_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn bump_generation(&mut self) -> u64 {
        if let Some(cancel) = self.discovery.take() {
            cancel.cancel();
        }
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
        // N-S1: Empty notes model means "Same as translation" and requires no probe call.
        if purpose == ModelPurpose::Notes && model.trim().is_empty() {
            self.models.chosen_notes = Some(String::new());
            self.models.probed_notes = Some((String::new(), BTreeMap::new()));
            self.pending_updates.push(SettingsUpdate::Probed {
                purpose: ModelPurpose::Notes,
                model: String::new(),
                latency_ms: 0,
            });
            return;
        }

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
            ModelPurpose::Notes => {
                self.models.chosen_notes = Some(model.clone());
                self.models.probed_notes = None;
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
        let plan = match self.validate_and_build_apply_plan() {
            Ok(plan) => plan,
            Err(reason) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Applying,
                    reason,
                });
                return;
            }
        };

        // Step 1 (SC-3): Snapshot current config.json bytes for exact rollback on failure.
        let previous_bytes = match self.snapshot_config_bytes() {
            Ok(bytes) => bytes,
            Err(reason) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::Applying,
                    reason,
                });
                return;
            }
        };

        // Step 2 & Step 3 (F-2, N-S1, SC-3): Build updates, write config.json, then save key
        // with config.json rollback on KeyStore failure.
        let (owned_updates, updated_prices) =
            self.build_apply_config_updates(&plan, previous_bytes.as_deref());
        let (next_key, next_hint) =
            match self.persist_apply_changes(&owned_updates, previous_bytes.as_deref()) {
                Ok(res) => res,
                Err(reason) => {
                    self.pending_updates.push(SettingsUpdate::Failed {
                        task: SettingsTask::Applying,
                        reason,
                    });
                    return;
                }
            };

        // Step 4 (SC-3, N-S1): Update in-memory config, swap live LlmSwitch client, emit Applied.
        self.commit_applied_settings(plan, updated_prices, next_key, next_hint);
    }

    fn validate_and_build_apply_plan(&self) -> Result<ApplyPlan, String> {
        // SC-3: Every chosen model must have passed its probe, and at least one probe must exist.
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
        let notes_pending_unprobed = match (&self.models.chosen_notes, &self.models.probed_notes) {
            (Some(chosen), Some((probed, _))) => chosen != probed,
            (Some(_), None) => true,
            (None, _) => false,
        };

        if translate_pending_unprobed
            || reply_pending_unprobed
            || notes_pending_unprobed
            || (self.models.probed_translate.is_none()
                && self.models.probed_reply.is_none()
                && self.models.probed_notes.is_none())
        {
            return Err("Pass the model test first.".to_string());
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
        let next_notes = self.models.probed_notes.clone();

        Ok(ApplyPlan {
            target_provider,
            target_base_url,
            next_translate_model,
            next_translate_extra,
            next_reply_model,
            next_reply_extra,
            next_notes,
        })
    }

    fn snapshot_config_bytes(&self) -> Result<Option<Vec<u8>>, String> {
        let config_path = self.data_dir.join("config.json");
        match fs::read(&config_path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("Could not read config file: {err}")),
        }
    }

    fn build_apply_config_updates(
        &self,
        plan: &ApplyPlan,
        previous_bytes: Option<&[u8]>,
    ) -> (Vec<(String, Value)>, PriceTable) {
        // Step 2 (F-2, N-S1): Write provider, translate_model/extra, reply_model/extra,
        // notes_model(/extra), api_base (Custom), prices.<model>. NEVER write any key value!
        let mut owned_updates: Vec<(String, Value)> = vec![
            (
                "provider".to_string(),
                Value::String(plan.target_provider.code().to_string()),
            ),
            (
                "translate_model".to_string(),
                Value::String(plan.next_translate_model.clone()),
            ),
            (
                "translate_extra".to_string(),
                Value::Object(
                    plan.next_translate_extra
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
            ),
            (
                "reply_model".to_string(),
                Value::String(plan.next_reply_model.clone()),
            ),
            (
                "reply_extra".to_string(),
                Value::Object(
                    plan.next_reply_extra
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
            ),
        ];

        if let Some((ref notes_model, ref notes_extra)) = plan.next_notes {
            owned_updates.push((
                "notes_model".to_string(),
                Value::String(notes_model.clone()),
            ));
            if !notes_model.is_empty() {
                owned_updates.push((
                    "notes_extra".to_string(),
                    Value::Object(
                        notes_extra
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    ),
                ));
            }
        }

        if plan.target_provider == Provider::Custom {
            owned_updates.push((
                "api_base".to_string(),
                Value::String(plan.target_base_url.clone()),
            ));
        }

        let mut updated_prices = self.config.prices.clone();
        let mut target_models = vec![plan.next_translate_model.as_str()];
        if plan.next_reply_model != plan.next_translate_model {
            target_models.push(plan.next_reply_model.as_str());
        }
        let notes_model_for_price: Option<&str> = match &plan.next_notes {
            Some((m, _)) if !m.is_empty() => Some(m.as_str()),
            Some(_) => None,
            None => {
                let cur = self.config.notes_model.trim();
                if cur.is_empty() {
                    None
                } else {
                    Some(cur)
                }
            }
        };
        if let Some(nm) = notes_model_for_price {
            if !target_models.contains(&nm) {
                target_models.push(nm);
            }
        }

        if plan.target_provider == Provider::OpenRouter {
            for model_id in target_models {
                if let Some(&price) = self.models.raw_provider_prices.get(model_id) {
                    updated_prices.insert(model_id.to_string(), price);
                    if let Ok(val) = serde_json::to_value(price) {
                        owned_updates.push((format!("prices.{model_id}"), val));
                    }
                }
            }
        } else {
            let public_prices = self.cached_public_prices();
            let price_updates = collect_missing_price_updates(
                plan.target_provider,
                &target_models,
                previous_bytes,
                public_prices.as_ref(),
            );
            for (model_id, price) in price_updates {
                updated_prices.insert(model_id.clone(), price);
                if let Ok(val) = serde_json::to_value(price) {
                    owned_updates.push((format!("prices.{model_id}"), val));
                }
            }
        }

        (owned_updates, updated_prices)
    }

    fn persist_apply_changes(
        &mut self,
        owned_updates: &[(String, Value)],
        previous_bytes: Option<&[u8]>,
    ) -> Result<(Option<ApiKey>, Option<KeyHint>), String> {
        let update_refs: Vec<(&str, Value)> = owned_updates
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();

        if let Err(err) = rtt_store::update_config_keys(&self.data_dir, &update_refs) {
            return Err(format!("Could not save settings: {err}"));
        }

        // Step 3 (SC-3): Save pending key to KeyStore; rollback config.json on failure.
        if let Some(ref draft) = self.pending {
            let stored = StoredKey {
                provider: draft.provider,
                key: draft.key.clone(),
            };
            if let Err(err) = self.key_store.save(&stored) {
                rollback_config_file(&self.data_dir, previous_bytes);
                return Err(err.to_string());
            }
            Ok((
                Some(draft.key.clone()),
                Some(KeyHint {
                    provider: draft.provider,
                    last4: draft.key.last4(),
                    origin: KeyOrigin::Stored,
                }),
            ))
        } else {
            let existing_key = self.resolve_active_key();
            Ok((existing_key, self.key_hint.clone()))
        }
    }

    fn commit_applied_settings(
        &mut self,
        plan: ApplyPlan,
        updated_prices: PriceTable,
        next_key: Option<ApiKey>,
        next_hint: Option<KeyHint>,
    ) {
        self.config.provider = plan.target_provider;
        if plan.target_provider == Provider::Custom {
            self.config.api_base = plan.target_base_url;
        }
        self.config.translate_model = plan.next_translate_model;
        self.config.translate_extra = plan.next_translate_extra;
        self.config.reply_model = plan.next_reply_model;
        self.config.reply_extra = plan.next_reply_extra;
        if let Some((notes_model, notes_extra)) = plan.next_notes {
            if notes_model.is_empty() {
                self.config.notes_model.clear();
            } else {
                self.config.notes_model = notes_model;
                self.config.notes_extra = notes_extra;
            }
        }
        self.config.prices = updated_prices;
        self.shared_prices.replace(self.config.prices.clone());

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

    fn handle_set_soniox_key(&mut self, key: &SecretText) {
        let Some(key) = SecretText::new(key.expose()) else {
            self.fail_soniox("Enter a Soniox API key.".to_string());
            return;
        };
        if let Some(ref store) = self.soniox_store {
            if let Err(reason) = store.save(&key) {
                self.fail_soniox(reason);
                return;
            }
        }
        self.use_soniox_key(Some(key), KeyOrigin::Stored);
    }

    fn handle_remove_soniox_key(&mut self) {
        if let Some(ref store) = self.soniox_store {
            if let Err(reason) = store.delete() {
                self.fail_soniox(reason);
                return;
            }
        }
        let env_key = std::env::var("SONIOX_API_KEY")
            .ok()
            .and_then(SecretText::new);
        self.use_soniox_key(env_key, KeyOrigin::EnvVar);
    }

    fn use_soniox_key(&mut self, key: Option<SecretText>, origin: KeyOrigin) {
        self.soniox_key_hint = key.as_ref().map(|k| SonioxKeyHint {
            last4: k.last4(),
            origin,
        });
        self.shared_soniox_key.set(key);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_set_soniox_native_translate(&mut self, on: bool) {
        if let Err(err) = rtt_store::update_config_keys(
            &self.data_dir,
            &[("soniox_native_translate", Value::Bool(on))],
        ) {
            self.fail_soniox(format!("Could not save Soniox settings: {err}"));
            return;
        }
        self.config.soniox_native_translate = on;
        self.soniox_native_flag.store(on, Ordering::Release);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn fail_soniox(&mut self, reason: String) {
        self.pending_updates.push(SettingsUpdate::Failed {
            task: SettingsTask::SavingSoniox,
            reason,
        });
    }

    fn handle_set_notes_enabled(&mut self, on: bool) {
        if let Err(err) =
            rtt_store::update_config_keys(&self.data_dir, &[("notes_enabled", Value::Bool(on))])
        {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                reason: format!("Could not save notes settings: {err}"),
            });
            return;
        }
        self.config.notes_enabled = on;
        self.notes_settings.set_enabled(on);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_set_export(&mut self, export: NotesExport) {
        let export = match export {
            NotesExport::Notion {
                parent,
                parent_title,
                review_db: None,
                review_db_title: None,
            } => {
                if let NotesExport::Notion {
                    parent: ref cur_parent,
                    review_db: ref cur_db,
                    review_db_title: ref cur_db_title,
                    ..
                } = self.config.notes_export
                {
                    if cur_parent == &parent {
                        NotesExport::Notion {
                            parent,
                            parent_title,
                            review_db: cur_db.clone(),
                            review_db_title: cur_db_title.clone(),
                        }
                    } else {
                        NotesExport::Notion {
                            parent,
                            parent_title,
                            review_db: None,
                            review_db_title: None,
                        }
                    }
                } else {
                    NotesExport::Notion {
                        parent,
                        parent_title,
                        review_db: None,
                        review_db_title: None,
                    }
                }
            }
            other => other,
        };
        let value = match serde_json::to_value(&export) {
            Ok(v) => v,
            Err(err) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::SavingNotes,
                    reason: format!("Could not save notes settings: {err}"),
                });
                return;
            }
        };
        if let Err(err) = rtt_store::update_config_keys(&self.data_dir, &[("notes_export", value)])
        {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                reason: format!("Could not save notes settings: {err}"),
            });
            return;
        }
        self.config.notes_export = export.clone();
        self.notes_settings.set_export(export);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_list_cli_sessions(
        &mut self,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
    ) {
        let generation = self.bump_generation();
        let cancel = CancelToken::new();
        self.discovery = Some(cancel.clone());
        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::ListingCliSessions));
        let job = WorkerJob::ListCliSessions {
            generation,
            lister: Arc::clone(&self.cli_session_lister),
            tab,
            offset,
            limit,
            refresh,
            cancel,
        };
        if !self.job_tx.as_ref().is_some_and(|tx| tx.send(job).is_ok()) {
            self.discovery = None;
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::ListingCliSessions,
                reason: "The settings worker is unavailable.".into(),
            });
        }
    }

    fn save_reply_backend(&mut self, backend: ReplyBackend) -> Result<(), String> {
        if let ReplyBackend::CliSession {
            agent,
            session_id,
            session_path,
            tool_mode,
            ..
        } = &backend
        {
            if !agent.supports_tool_mode(*tool_mode) {
                return Err(format!(
                    "{} does not support {}.",
                    agent.label(),
                    tool_mode.label()
                ));
            }
            if matches!(session_id.trim(), "" | "last")
                || (*agent == CliAgentKind::Pi && session_path.is_none())
            {
                return Err("Select a specific CLI session from the refreshed list.".into());
            }
        }
        let value = serde_json::to_value(&backend).map_err(|err| err.to_string())?;
        rtt_store::update_config_keys(&self.data_dir, &[("reply_backend", value)])
            .map_err(|err| format!("Could not save reply coach: {err}"))?;
        self.reply_backend.set(backend.clone());
        self.config.reply_backend = backend;
        Ok(())
    }

    fn handle_list_destinations(&mut self) {
        let gen = self.bump_generation();
        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::ListingDestinations));
        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::ListDestinations {
                generation: gen,
                lister: Arc::clone(&self.destination_lister),
            });
        }
    }

    fn handle_set_review(&mut self, on: bool) {
        if let Err(err) =
            rtt_store::update_config_keys(&self.data_dir, &[("notes_review", Value::Bool(on))])
        {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                reason: format!("Could not save notes settings: {err}"),
            });
            return;
        }
        self.config.notes_review = on;
        self.notes_settings.set_review(on);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_set_review_database(&mut self, id: String, title: String) {
        let next_export = match &self.config.notes_export {
            NotesExport::Notion {
                parent,
                parent_title,
                ..
            } => NotesExport::Notion {
                parent: parent.clone(),
                parent_title: parent_title.clone(),
                review_db: Some(id),
                review_db_title: Some(title),
            },
            _ => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::SavingNotes,
                    reason: "Select a Notion export destination first.".to_string(),
                });
                return;
            }
        };
        let value = match serde_json::to_value(&next_export) {
            Ok(v) => v,
            Err(err) => {
                self.pending_updates.push(SettingsUpdate::Failed {
                    task: SettingsTask::SavingNotes,
                    reason: format!("Could not save notes settings: {err}"),
                });
                return;
            }
        };
        if let Err(err) = rtt_store::update_config_keys(&self.data_dir, &[("notes_export", value)])
        {
            self.pending_updates.push(SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                reason: format!("Could not save notes settings: {err}"),
            });
            return;
        }
        self.config.notes_export = next_export.clone();
        self.notes_settings.set_export(next_export);
        self.pending_updates
            .push(SettingsUpdate::Status(self.status()));
    }

    fn handle_list_review_databases(&mut self) {
        let gen = self.bump_generation();
        self.pending_updates
            .push(SettingsUpdate::Busy(SettingsTask::ListingReviewDatabases));
        if let Some(ref tx) = self.job_tx {
            let _ = tx.send(WorkerJob::ListReviewDatabases {
                generation: gen,
                lister: Arc::clone(&self.review_db_lister),
            });
        }
    }

    fn handle_check_reviews(&mut self) {
        self.review_trigger.check_now();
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
    fn apply_backfill_prices(&mut self, public_prices: &PriceTable) {
        if !supports_public_prices(self.config.provider) {
            return;
        }
        let config_path = self.data_dir.join("config.json");
        let existing_bytes = match fs::read(&config_path) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => {
                log::warn!("failed to read config.json during price backfill: {err}");
                return;
            }
        };

        let mut target_models = vec![self.config.translate_model.as_str()];
        if self.config.reply_model != self.config.translate_model {
            target_models.push(self.config.reply_model.as_str());
        }
        let notes_model = self.config.notes_model.trim();
        if !notes_model.is_empty() && !target_models.contains(&notes_model) {
            target_models.push(notes_model);
        }

        let price_updates = collect_missing_price_updates(
            self.config.provider,
            &target_models,
            existing_bytes.as_deref(),
            Some(public_prices),
        );
        if price_updates.is_empty() {
            return;
        }

        let mut owned_updates: Vec<(String, Value)> = Vec::with_capacity(price_updates.len());
        for (model_id, price) in &price_updates {
            if let Ok(val) = serde_json::to_value(price) {
                owned_updates.push((format!("prices.{model_id}"), val));
            }
        }
        let update_refs: Vec<(&str, Value)> = owned_updates
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();

        if let Err(err) = rtt_store::update_config_keys(&self.data_dir, &update_refs) {
            log::warn!("failed to save backfilled prices: {err}");
            return;
        }

        for (model_id, price) in price_updates {
            self.config.prices.insert(model_id, price);
        }
        self.shared_prices.replace(self.config.prices.clone());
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
            SettingsCommand::ListCliSessions {
                tab,
                offset,
                limit,
                refresh,
            } => self.handle_list_cli_sessions(tab, offset, limit, refresh),
            SettingsCommand::SetReplyBackend(backend) => {
                if self.discovery.is_some() {
                    self.bump_generation();
                }
                let update = match self.save_reply_backend(backend) {
                    Ok(()) => SettingsUpdate::Status(self.status()),
                    Err(reason) => SettingsUpdate::Failed {
                        task: SettingsTask::SavingReplyBackend,
                        reason,
                    },
                };
                self.pending_updates.push(update);
            }
            SettingsCommand::Refresh => self.handle_refresh(),
            SettingsCommand::SetNotesEnabled(on) => self.handle_set_notes_enabled(on),
            SettingsCommand::ListDestinations => self.handle_list_destinations(),
            SettingsCommand::SetExport(export) => self.handle_set_export(export),
            SettingsCommand::SetReview(on) => self.handle_set_review(on),
            SettingsCommand::SetReviewDatabase { id, title } => {
                self.handle_set_review_database(id, title)
            }
            SettingsCommand::ListReviewDatabases => self.handle_list_review_databases(),
            SettingsCommand::CheckReviews => self.handle_check_reviews(),
            SettingsCommand::SetSonioxKey(key) => self.handle_set_soniox_key(&key),
            SettingsCommand::RemoveSonioxKey => self.handle_remove_soniox_key(),
            SettingsCommand::SetSonioxNativeTranslate(on) => {
                self.handle_set_soniox_native_translate(on);
            }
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
                    public_prices,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    self.apply_same_provider_model_preference(provider, &mut catalog.chat);

                    let mut raw_provider_prices = BTreeMap::new();
                    if provider == Provider::OpenRouter {
                        for m in &catalog.chat {
                            if let Some(p) = m.price {
                                raw_provider_prices.insert(m.id.clone(), p);
                            }
                        }
                    }

                    let default_prices = PriceTable::with_defaults();
                    let effective_public = public_prices.or_else(|| self.cached_public_prices());
                    for model in &mut catalog.chat {
                        model.price = resolve_model_price(
                            provider,
                            &model.id,
                            model.price,
                            &self.config.prices,
                            &default_prices,
                            effective_public.as_ref(),
                        );
                    }

                    let chat = catalog.chat.clone();
                    let speech = catalog.speech.clone();
                    self.models.raw_provider_prices = raw_provider_prices;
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
                        ModelPurpose::Notes => {
                            self.models.chosen_notes.as_deref() == Some(model.as_str())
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
                        ModelPurpose::Notes => {
                            self.models.probed_notes = Some((model.clone(), probe.extra));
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
                WorkerEvent::BackfillReady(public_prices) => {
                    self.apply_backfill_prices(&public_prices);
                }
                WorkerEvent::CliSessions { generation, page } => {
                    if generation == current_gen {
                        self.discovery = None;
                        self.pending_updates.push(SettingsUpdate::CliSessions(page));
                    }
                }
                WorkerEvent::Destinations {
                    generation,
                    items,
                    problems,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    self.pending_updates
                        .push(SettingsUpdate::Destinations { items, problems });
                }
                WorkerEvent::ReviewDatabases {
                    generation,
                    items,
                    problems,
                } => {
                    if generation != current_gen {
                        continue;
                    }
                    self.pending_updates
                        .push(SettingsUpdate::ReviewDatabases { items, problems });
                }
            }
        }

        std::mem::take(&mut self.pending_updates)
    }

    fn status(&self) -> SettingsStatus {
        let notes = self.notes_settings.snapshot();
        SettingsStatus {
            provider: self.config.provider,
            base_url: self.config.effective_api_base(),
            key: self.key_hint.clone(),
            translate_model: self.config.translate_model.clone(),
            reply_model: self.config.reply_model.clone(),
            reply_backend: self.reply_backend.get(),
            notes_enabled: notes.enabled,
            notes_model: self.config.notes_model.clone(),
            notes_export: notes.export,
            notes_review: notes.review,
            soniox_key: self.soniox_key_hint.clone(),
            soniox_native_translate: self.config.soniox_native_translate,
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

/// Resolves a chat model's price using the P-1 priority order:
/// 1. OpenRouter provider catalog price
/// 2. `config.json` `prices.<id>`
/// 3. Built-in defaults (`PriceTable::with_defaults`)
/// 4. Public OpenRouter price catalog (`OpenAi` / `Gemini` / `Anthropic`)
/// 5. `None`
fn resolve_model_price(
    provider: Provider,
    model_id: &str,
    provider_price: Option<Price>,
    config_prices: &PriceTable,
    default_prices: &PriceTable,
    public_prices: Option<&PriceTable>,
) -> Option<Price> {
    if provider == Provider::OpenRouter {
        if let Some(price) = provider_price {
            return Some(price);
        }
    }
    if let Some(price) = config_prices.get(model_id) {
        return Some(*price);
    }
    if let Some(price) = default_prices.get(model_id) {
        return Some(*price);
    }
    public_prices.and_then(|table| lookup_public_price(table, provider, model_id))
}

fn config_has_price(raw_bytes: Option<&[u8]>, model_id: &str) -> bool {
    let Some(bytes) = raw_bytes else {
        return false;
    };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    root.get("prices")
        .and_then(Value::as_object)
        .is_some_and(|prices| prices.contains_key(model_id))
}

fn collect_missing_price_updates(
    provider: Provider,
    model_ids: &[&str],
    existing_config_bytes: Option<&[u8]>,
    public_prices: Option<&PriceTable>,
) -> Vec<(String, Price)> {
    let default_prices = PriceTable::with_defaults();
    let mut updates = Vec::new();
    for &model_id in model_ids {
        if config_has_price(existing_config_bytes, model_id) {
            continue;
        }
        let price = default_prices.get(model_id).copied().or_else(|| {
            public_prices.and_then(|table| lookup_public_price(table, provider, model_id))
        });
        if let Some(price) = price {
            updates.push((model_id.to_string(), price));
        }
    }
    updates
}

fn get_or_fetch_public_prices(
    ops: &dyn CatalogOps,
    cache: &Mutex<Option<PriceTable>>,
) -> Option<PriceTable> {
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Some(cached);
    }
    match ops.fetch_public_prices() {
        Ok(table) => {
            let mut guard = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = Some(table.clone());
            Some(table)
        }
        Err(err) => {
            log::warn!("failed to fetch public price catalog: {err}");
            None
        }
    }
}

fn run_worker_loop(
    job_rx: Receiver<WorkerJob>,
    event_tx: Sender<WorkerEvent>,
    generation: Arc<AtomicU64>,
    public_prices_cache: Arc<Mutex<Option<PriceTable>>>,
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
                    Ok(catalog) => {
                        let public_prices = if supports_public_prices(provider) {
                            get_or_fetch_public_prices(ops.as_ref(), &public_prices_cache)
                        } else {
                            None
                        };
                        if job_gen != generation.load(Ordering::SeqCst) {
                            continue;
                        }
                        WorkerEvent::Listed {
                            generation: job_gen,
                            provider,
                            last4,
                            pending,
                            catalog,
                            public_prices,
                        }
                    }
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
            WorkerJob::BackfillPrices => {
                if let Some(table) = get_or_fetch_public_prices(ops.as_ref(), &public_prices_cache)
                {
                    let _ = event_tx.send(WorkerEvent::BackfillReady(table));
                }
            }
            WorkerJob::ListCliSessions {
                generation: job_gen,
                lister,
                tab,
                offset,
                limit,
                refresh,
                cancel,
            } => {
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let page = lister.list_page(tab, offset, limit, refresh, &cancel);
                let _ = event_tx.send(WorkerEvent::CliSessions {
                    generation: job_gen,
                    page,
                });
            }
            WorkerJob::ListDestinations {
                generation: job_gen,
                lister,
            } => {
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let (items, problems) = lister.list();
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let _ = event_tx.send(WorkerEvent::Destinations {
                    generation: job_gen,
                    items,
                    problems,
                });
            }
            WorkerJob::ListReviewDatabases {
                generation: job_gen,
                lister,
            } => {
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let (items, problems) = lister.list();
                if job_gen != generation.load(Ordering::SeqCst) {
                    continue;
                }
                let _ = event_tx.send(WorkerEvent::ReviewDatabases {
                    generation: job_gen,
                    items,
                    problems,
                });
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

#[cfg(test)]
mod review_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    use rtt_core::{NotesSettings, ReviewDatabase};
    use rtt_llm::MemoryKeyStore;

    static REVIEW_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = REVIEW_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rtt-review-settings-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct NoopCatalogOps;

    impl CatalogOps for NoopCatalogOps {
        fn list_models(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
        ) -> Result<ModelCatalog, CatalogError> {
            Ok(ModelCatalog {
                chat: Vec::new(),
                speech: Vec::new(),
                other_count: 0,
            })
        }

        fn probe_model(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
            _model: &str,
            _purpose: ModelPurpose,
            _target: Lang,
        ) -> Result<Probe, CatalogError> {
            Ok(Probe {
                latency_ms: 10,
                extra: BTreeMap::new(),
            })
        }
    }

    struct FakeReviewDbLister {
        items: Vec<ReviewDatabase>,
        problems: Vec<String>,
        delay: Duration,
        calls: AtomicUsize,
    }

    impl ReviewDbLister for FakeReviewDbLister {
        fn list(&self) -> (Vec<ReviewDatabase>, Vec<String>) {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if !self.delay.is_zero() {
                thread::sleep(self.delay);
            }
            (self.items.clone(), self.problems.clone())
        }
    }

    struct CountingReviewTrigger {
        calls: AtomicUsize,
    }

    impl ReviewTrigger for CountingReviewTrigger {
        fn check_now(&self) {
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn poll_until(
        ctrl: &mut SettingsController,
        timeout: Duration,
        mut done: impl FnMut(&[SettingsUpdate]) -> bool,
    ) -> Vec<SettingsUpdate> {
        let deadline = Instant::now() + timeout;
        let mut all = Vec::new();
        while Instant::now() < deadline {
            all.extend(ctrl.poll());
            if done(&all) {
                return all;
            }
            thread::sleep(Duration::from_millis(10));
        }
        all.extend(ctrl.poll());
        all
    }

    #[test]
    fn review_settings_commands_persist_and_preserve_memory_on_failure() {
        let dir = TempDir::new("persist");
        fs::write(dir.0.join("config.json"), "{\n  \"keep_me\": 7\n}\n").expect("seed config");

        let shared_notes = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            export: NotesExport::Off,
            review: true,
        });
        let trigger = Arc::new(CountingReviewTrigger {
            calls: AtomicUsize::new(0),
        });

        let mut ctrl = SettingsController::with_catalog_ops(
            dir.0.clone(),
            Config::default(),
            Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
            KeySource::Missing,
            LlmSwitch::new(None),
            None,
            Arc::new(NoopCatalogOps),
        )
        .with_notes_settings(shared_notes.clone())
        .with_review_trigger(Arc::clone(&trigger) as Arc<dyn ReviewTrigger>);

        // 1. SetReview(false) persists notes_review and updates SharedNotesSettings.
        ctrl.send(SettingsCommand::SetReview(false));
        let u1 = ctrl.poll();
        assert!(u1
            .iter()
            .any(|u| matches!(u, SettingsUpdate::Status(st) if !st.notes_review)));
        assert!(!shared_notes.snapshot().review);
        assert!(!rtt_store::load_config(&dir.0).config.notes_review);

        // 2. SetReviewDatabase fails cleanly when export is not Notion.
        ctrl.send(SettingsCommand::SetReviewDatabase {
            id: "db-1".to_string(),
            title: "Meeting Reviews".to_string(),
        });
        let u_non_notion = ctrl.poll();
        assert!(u_non_notion.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                ..
            }
        )));

        // 3. Switch to Notion, then SetReviewDatabase updates review_db and persists.
        ctrl.send(SettingsCommand::SetExport(NotesExport::Notion {
            parent: "page-1".to_string(),
            parent_title: "Team Hub".to_string(),
            review_db: None,
            review_db_title: None,
        }));
        let _ = ctrl.poll();

        ctrl.send(SettingsCommand::SetReviewDatabase {
            id: "db-42".to_string(),
            title: "Brief Reviews".to_string(),
        });
        let u_db = ctrl.poll();
        let expected_notion = NotesExport::Notion {
            parent: "page-1".to_string(),
            parent_title: "Team Hub".to_string(),
            review_db: Some("db-42".to_string()),
            review_db_title: Some("Brief Reviews".to_string()),
        };
        assert!(u_db.iter().any(
            |u| matches!(u, SettingsUpdate::Status(st) if st.notes_export == expected_notion)
        ));
        assert_eq!(shared_notes.snapshot().export, expected_notion);
        assert_eq!(
            rtt_store::load_config(&dir.0).config.notes_export,
            expected_notion
        );

        // Re-selecting the same Notion parent without review_db preserves the existing review_db.
        ctrl.send(SettingsCommand::SetExport(NotesExport::Notion {
            parent: "page-1".to_string(),
            parent_title: "Team Hub".to_string(),
            review_db: None,
            review_db_title: None,
        }));
        let _ = ctrl.poll();
        assert_eq!(ctrl.status().notes_export, expected_notion);

        // 4. CheckReviews calls ReviewTrigger::check_now.
        ctrl.send(SettingsCommand::CheckReviews);
        assert_eq!(trigger.calls.load(Ordering::SeqCst), 1);

        // 5. Corrupt config.json -> Failed(SavingNotes), in-memory values unchanged.
        fs::write(dir.0.join("config.json"), "{ broken").expect("corrupt config");
        ctrl.send(SettingsCommand::SetReview(true));
        let u_err1 = ctrl.poll();
        assert!(u_err1.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                ..
            }
        )));
        assert!(!shared_notes.snapshot().review);
        assert!(!ctrl.status().notes_review);

        ctrl.send(SettingsCommand::SetReviewDatabase {
            id: "db-99".to_string(),
            title: "Other".to_string(),
        });
        let u_err2 = ctrl.poll();
        assert!(u_err2.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::SavingNotes,
                ..
            }
        )));
        assert_eq!(shared_notes.snapshot().export, expected_notion);
    }

    #[test]
    fn list_review_databases_runs_off_thread_and_cancel_discards_stale() {
        let dir = TempDir::new("list-dbs");
        let items = vec![
            ReviewDatabase {
                id: "db-ok".to_string(),
                title: "Meeting Reviews".to_string(),
                valid: true,
            },
            ReviewDatabase {
                id: "db-bad".to_string(),
                title: "Notes Archive".to_string(),
                valid: false,
            },
        ];
        let problems = vec!["Notion workspace sync warning".to_string()];
        let lister = Arc::new(FakeReviewDbLister {
            items: items.clone(),
            problems: problems.clone(),
            delay: Duration::from_millis(120),
            calls: AtomicUsize::new(0),
        });

        let mut ctrl = SettingsController::with_catalog_ops(
            dir.0.clone(),
            Config::default(),
            Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
            KeySource::Missing,
            LlmSwitch::new(None),
            None,
            Arc::new(NoopCatalogOps),
        )
        .with_review_db_lister(Arc::clone(&lister) as Arc<dyn ReviewDbLister>);

        let started = Instant::now();
        ctrl.send(SettingsCommand::ListReviewDatabases);
        assert!(
            started.elapsed() < Duration::from_millis(60),
            "ListReviewDatabases must not block caller thread"
        );

        let updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
            u.iter()
                .any(|x| matches!(x, SettingsUpdate::ReviewDatabases { .. }))
        });
        assert!(updates.iter().any(|u| matches!(
            u,
            SettingsUpdate::Busy(SettingsTask::ListingReviewDatabases)
        )));
        assert!(updates.iter().any(|u| matches!(
            u,
            SettingsUpdate::ReviewDatabases {
                items: got_items,
                problems: got_problems,
            } if *got_items == items && *got_problems == problems
        )));
        assert_eq!(lister.calls.load(Ordering::SeqCst), 1);

        // Cancel discards an in-flight review database listing.
        ctrl.send(SettingsCommand::ListReviewDatabases);
        thread::sleep(Duration::from_millis(20));
        ctrl.send(SettingsCommand::Cancel);
        let _ = ctrl.poll();
        thread::sleep(Duration::from_millis(180));
        let stale = ctrl.poll();
        assert!(!stale
            .iter()
            .any(|u| matches!(u, SettingsUpdate::ReviewDatabases { .. })));
    }
}

#[cfg(test)]
mod apply_rollback_pinning_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    use rtt_core::{LlmAvailability, ModelKind, SecretText};
    use rtt_llm::{KeyStoreError, MemoryKeyStore};

    static PIN_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = PIN_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rtt-settings-pin-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct CountingFailingKeyStore {
        inner: MemoryKeyStore,
        save_calls: AtomicUsize,
    }

    impl CountingFailingKeyStore {
        fn new() -> Self {
            Self {
                inner: MemoryKeyStore::new(),
                save_calls: AtomicUsize::new(0),
            }
        }
    }

    impl KeyStore for CountingFailingKeyStore {
        fn load(&self) -> Result<Option<StoredKey>, KeyStoreError> {
            self.inner.load()
        }

        fn save(&self, _key: &StoredKey) -> Result<(), KeyStoreError> {
            self.save_calls.fetch_add(1, Ordering::SeqCst);
            Err(KeyStoreError("injected keystore save failure".to_string()))
        }

        fn delete(&self) -> Result<(), KeyStoreError> {
            self.inner.delete()
        }
    }

    struct StubCatalogOps;

    impl CatalogOps for StubCatalogOps {
        fn list_models(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
        ) -> Result<ModelCatalog, CatalogError> {
            Ok(ModelCatalog {
                chat: vec![
                    ModelInfo {
                        id: "m-translate".to_string(),
                        kind: ModelKind::Chat,
                        price: None,
                        suggested: true,
                    },
                    ModelInfo {
                        id: "m-notes".to_string(),
                        kind: ModelKind::Chat,
                        price: None,
                        suggested: false,
                    },
                ],
                speech: Vec::new(),
                other_count: 0,
            })
        }

        fn probe_model(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
            _model: &str,
            _purpose: ModelPurpose,
            _target: Lang,
        ) -> Result<Probe, CatalogError> {
            Ok(Probe {
                latency_ms: 5,
                extra: BTreeMap::new(),
            })
        }
    }

    fn poll_until(
        ctrl: &mut SettingsController,
        timeout: Duration,
        mut done: impl FnMut(&[SettingsUpdate]) -> bool,
    ) -> Vec<SettingsUpdate> {
        let deadline = Instant::now() + timeout;
        let mut all = Vec::new();
        while Instant::now() < deadline {
            all.extend(ctrl.poll());
            if done(&all) {
                return all;
            }
            thread::sleep(Duration::from_millis(10));
        }
        all.extend(ctrl.poll());
        all
    }

    #[test]
    fn handle_apply_rollback_removes_newly_created_config_when_absent_and_keystore_fails() {
        let dir = TempDir::new("absent-rollback");
        let config_path = dir.0.join("config.json");
        assert!(!config_path.exists());

        let store = Arc::new(CountingFailingKeyStore::new());
        let switch = LlmSwitch::new(None);
        let shared_prices = SharedPriceTable::new(PriceTable::new());
        let mut ctrl = SettingsController::with_catalog_ops(
            dir.0.clone(),
            Config::default(),
            Arc::clone(&store) as Arc<dyn KeyStore>,
            KeySource::Missing,
            Arc::clone(&switch),
            None,
            Arc::new(StubCatalogOps),
        )
        .with_shared_prices(shared_prices.clone());

        ctrl.send(SettingsCommand::SubmitKey {
            key: SecretText::new("custom-secret-key-9999").unwrap(),
            provider: Some(Provider::Custom),
            base_url: Some("https://example.invalid/v1".to_string()),
        });
        let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
            u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
        });

        ctrl.send(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "m-translate".to_string(),
        });
        let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
            u.iter().any(|x| {
                matches!(
                    x,
                    SettingsUpdate::Probed {
                        purpose: ModelPurpose::Translate,
                        ..
                    }
                )
            })
        });
        ctrl.send(SettingsCommand::Choose {
            purpose: ModelPurpose::Notes,
            model: "m-notes".to_string(),
        });
        let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
            u.iter().any(|x| {
                matches!(
                    x,
                    SettingsUpdate::Probed {
                        purpose: ModelPurpose::Notes,
                        ..
                    }
                )
            })
        });

        ctrl.send(SettingsCommand::Apply);
        let updates = ctrl.poll();
        assert!(updates.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason
            } if reason.contains("injected keystore save failure")
        )));
        assert_eq!(store.save_calls.load(Ordering::SeqCst), 1);
        assert!(
            !config_path.exists(),
            "newly created config.json must be removed on KeyStore failure rollback"
        );
        assert!(!switch.available());
        assert_eq!(ctrl.config.provider, Provider::OpenAi);
        assert!(ctrl.pending.is_some());
        assert!(ctrl.models.probed_translate.is_some());
        assert!(ctrl.models.probed_notes.is_some());
        assert!(shared_prices.snapshot().get("m-translate").is_none());
        assert!(shared_prices.snapshot().get("m-notes").is_none());
    }

    #[test]
    fn handle_apply_fails_at_config_read_and_write_before_touching_keystore() {
        // Case 1: config.json is a directory -> fails during Step 1 snapshot read.
        let dir1 = TempDir::new("read-fail");
        fs::create_dir_all(dir1.0.join("config.json")).expect("create blocking dir");
        let store1 = Arc::new(CountingFailingKeyStore::new());
        let switch1 = LlmSwitch::new(None);
        let mut ctrl1 = SettingsController::with_catalog_ops(
            dir1.0.clone(),
            Config::default(),
            Arc::clone(&store1) as Arc<dyn KeyStore>,
            KeySource::Missing,
            Arc::clone(&switch1),
            None,
            Arc::new(StubCatalogOps),
        );
        ctrl1.send(SettingsCommand::SubmitKey {
            key: SecretText::new("gsk_test_key_1111").unwrap(),
            provider: None,
            base_url: None,
        });
        let _ = poll_until(&mut ctrl1, Duration::from_secs(2), |u| {
            u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
        });
        ctrl1.send(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "m-translate".to_string(),
        });
        let _ = poll_until(&mut ctrl1, Duration::from_secs(2), |u| {
            u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
        });

        ctrl1.send(SettingsCommand::Apply);
        let u1 = ctrl1.poll();
        assert!(u1.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason
            } if reason.starts_with("Could not read config file:")
        )));
        assert_eq!(store1.save_calls.load(Ordering::SeqCst), 0);
        assert!(!switch1.available());
        assert!(ctrl1.pending.is_some());

        // Case 2: config.json contains corrupt JSON -> fails during Step 2 update_config_keys.
        let dir2 = TempDir::new("write-fail");
        let corrupt = "{corrupt json";
        fs::write(dir2.0.join("config.json"), corrupt).expect("write corrupt config");
        let store2 = Arc::new(CountingFailingKeyStore::new());
        let switch2 = LlmSwitch::new(None);
        let mut ctrl2 = SettingsController::with_catalog_ops(
            dir2.0.clone(),
            Config::default(),
            Arc::clone(&store2) as Arc<dyn KeyStore>,
            KeySource::Missing,
            Arc::clone(&switch2),
            None,
            Arc::new(StubCatalogOps),
        );
        ctrl2.send(SettingsCommand::SubmitKey {
            key: SecretText::new("gsk_test_key_2222").unwrap(),
            provider: None,
            base_url: None,
        });
        let _ = poll_until(&mut ctrl2, Duration::from_secs(2), |u| {
            u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
        });
        ctrl2.send(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "m-translate".to_string(),
        });
        let _ = poll_until(&mut ctrl2, Duration::from_secs(2), |u| {
            u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
        });

        ctrl2.send(SettingsCommand::Apply);
        let u2 = ctrl2.poll();
        assert!(u2.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason
            } if reason.starts_with("Could not save settings:")
        )));
        assert_eq!(store2.save_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            fs::read_to_string(dir2.0.join("config.json")).unwrap(),
            corrupt
        );
        assert!(!switch2.available());
        assert!(ctrl2.pending.is_some());
    }

    #[test]
    fn handle_apply_rejects_unprobed_reply_or_notes_even_when_translate_probed() {
        let dir = TempDir::new("partial-unprobed");
        let store = Arc::new(CountingFailingKeyStore::new());
        let mut ctrl = SettingsController::with_catalog_ops(
            dir.0.clone(),
            Config::default(),
            Arc::clone(&store) as Arc<dyn KeyStore>,
            KeySource::Missing,
            LlmSwitch::new(None),
            None,
            Arc::new(StubCatalogOps),
        );

        ctrl.models.chosen_translate = Some("m-translate".to_string());
        ctrl.models.probed_translate = Some(("m-translate".to_string(), BTreeMap::new()));
        ctrl.models.chosen_reply = Some("m-reply-unprobed".to_string());
        ctrl.models.probed_reply = None;

        ctrl.send(SettingsCommand::Apply);
        let u1 = ctrl.poll();
        assert!(u1.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason
            } if reason == "Pass the model test first."
        )));

        ctrl.models.chosen_reply = None;
        ctrl.models.chosen_notes = Some("m-notes-new".to_string());
        ctrl.models.probed_notes = Some(("m-notes-old".to_string(), BTreeMap::new()));
        ctrl.send(SettingsCommand::Apply);
        let u2 = ctrl.poll();
        assert!(u2.iter().any(|u| matches!(
            u,
            SettingsUpdate::Failed {
                task: SettingsTask::Applying,
                reason
            } if reason == "Pass the model test first."
        )));
        assert_eq!(store.save_calls.load(Ordering::SeqCst), 0);
        assert!(!dir.0.join("config.json").exists());
    }
}

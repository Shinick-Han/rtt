//! Tests for `SettingsController` covering `onboard-plan` SC-T1..SC-T4, SC-5, and C-T5.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CancelToken, CliAgentKind, CliSessionCandidate, CliSessionLister, CliSessionPage, CliToolMode,
    CoachTab, Config, Destination, DestinationLister, KeyOrigin, Lang, LlmAvailability, ModelInfo,
    ModelKind, ModelPurpose, NotesExport, NotesSettings, Price, PriceTable, Provider, ReplyBackend,
    SecretText, SharedNotesSettings, SharedPriceTable, SharedReplyBackend,
};
use rtt_llm::catalog::{CatalogError, ModelCatalog, Probe};
use rtt_llm::{
    ApiKey, KeySource, KeyStore, KeyStoreError, LlmSwitch, MemoryKeyStore, OpenAiClient, StoredKey,
};
use rtt_session::settings::CatalogOps;
use rtt_session::SettingsController;
use rtt_session_core::{
    KeyHint, SettingsBackend, SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate,
    SharedSonioxKey, SonioxKeyHint, SonioxKeyStore,
};
use rtt_store::load_config;
use serde_json::Value;

static SETTINGS_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = SETTINGS_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-settings-test-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

struct FakeCatalogOps {
    list_calls: AtomicUsize,
    probe_calls: AtomicUsize,
    list_delay: Mutex<Duration>,
    catalog: Mutex<ModelCatalog>,
    probe_extra: Mutex<BTreeMap<String, Value>>,
    probe_fail: AtomicBool,
}

impl FakeCatalogOps {
    fn new(chat: Vec<ModelInfo>) -> Self {
        let mut extra = BTreeMap::new();
        extra.insert(
            "reasoning_effort".to_string(),
            Value::String("minimal".to_string()),
        );
        Self {
            list_calls: AtomicUsize::new(0),
            probe_calls: AtomicUsize::new(0),
            list_delay: Mutex::new(Duration::ZERO),
            catalog: Mutex::new(ModelCatalog {
                chat,
                speech: Vec::new(),
                other_count: 0,
            }),
            probe_extra: Mutex::new(extra),
            probe_fail: AtomicBool::new(false),
        }
    }

    fn with_list_delay(self, delay: Duration) -> Self {
        *self.list_delay.lock().unwrap() = delay;
        self
    }

    fn list_call_count(&self) -> usize {
        self.list_calls.load(Ordering::SeqCst)
    }
}

impl CatalogOps for FakeCatalogOps {
    fn list_models(
        &self,
        _provider: Provider,
        _base: &str,
        _key: &ApiKey,
    ) -> Result<ModelCatalog, CatalogError> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        let delay = *self.list_delay.lock().unwrap();
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        Ok(self.catalog.lock().unwrap().clone())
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
        self.probe_calls.fetch_add(1, Ordering::SeqCst);
        if self.probe_fail.load(Ordering::Acquire) {
            return Err(CatalogError::NotFound("Model not found.".to_string()));
        }
        Ok(Probe {
            latency_ms: 420,
            extra: self.probe_extra.lock().unwrap().clone(),
        })
    }
}

struct FailingSaveKeyStore {
    inner: MemoryKeyStore,
}

impl KeyStore for FailingSaveKeyStore {
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError> {
        self.inner.load()
    }

    fn save(&self, _key: &StoredKey) -> Result<(), KeyStoreError> {
        Err(KeyStoreError(
            "Could not save credential (injected)".to_string(),
        ))
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.inner.delete()
    }
}

#[test]
fn sc_t1_submit_choose_x2_apply_updates_keystore_config_and_llm_switch() {
    let dir = TempDir::new("sc-t1");
    let store = Arc::new(MemoryKeyStore::new());
    let switch = LlmSwitch::new(None);
    assert!(!switch.available());

    let ops = Arc::new(FakeCatalogOps::new(vec![ModelInfo {
        id: "openai/gpt-5.4-mini".to_string(),
        kind: ModelKind::Chat,
        price: Some(Price {
            input: 0.75,
            cached_input: 0.075,
            output: 4.5,
        }),
        suggested: true,
    }]));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::clone(&store) as Arc<dyn KeyStore>,
        KeySource::Missing,
        Arc::clone(&switch),
        None,
        ops,
    );

    // 1. SubmitKey (auto-detects OpenRouter from sk-or-)
    let raw_key = "sk-or-v1-secret-value-f2a9";
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new(raw_key).unwrap(),
        provider: None,
        base_url: None,
    });

    let updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert!(updates
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Busy(SettingsTask::Listing))));
    assert!(updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Models {
            provider: Provider::OpenRouter,
            last4,
            pending: true,
            ..
        } if last4 == "f2a9"
    )));
    // Pending key must NOT be persisted before Apply (SC-2)
    assert_eq!(store.load().unwrap(), None);
    assert!(!switch.available());

    // 2. Choose Translate + Choose Reply -> Probed x2
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Translate,
        model: "openai/gpt-5.4-mini".to_string(),
    });
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Reply,
        model: "openai/gpt-5.4-mini".to_string(),
    });

    let probe_updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter()
            .filter(|x| matches!(x, SettingsUpdate::Probed { .. }))
            .count()
            == 2
    });
    assert!(probe_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Probed {
            purpose: ModelPurpose::Translate,
            model,
            latency_ms: 420
        } if model == "openai/gpt-5.4-mini"
    )));
    assert!(probe_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Probed {
            purpose: ModelPurpose::Reply,
            model,
            latency_ms: 420
        } if model == "openai/gpt-5.4-mini"
    )));

    // 3. Apply -> Applied; KeyStore, config.json, and LlmSwitch all updated
    ctrl.send(SettingsCommand::Apply);
    let apply_updates = ctrl.poll();
    assert!(apply_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Applied(st)
            if st.provider == Provider::OpenRouter
                && st.translate_model == "openai/gpt-5.4-mini"
                && st.reply_model == "openai/gpt-5.4-mini"
                && st.key == Some(KeyHint {
                    provider: Provider::OpenRouter,
                    last4: "f2a9".to_string(),
                    origin: KeyOrigin::Stored,
                })
    )));

    // KeyStore updated
    let saved = store.load().unwrap().expect("stored key");
    assert_eq!(saved.provider, Provider::OpenRouter);
    assert_eq!(saved.key.last4(), "f2a9");

    // LlmSwitch updated
    assert!(switch.available());

    // config.json updated with F-2 keys (including OpenRouter prices.<model>) and NO secret key
    let raw_cfg = fs::read_to_string(dir.path().join("config.json")).expect("read config.json");
    assert!(!raw_cfg.contains(raw_key));
    let loaded = load_config(&dir.path());
    assert_eq!(loaded.config.provider, Provider::OpenRouter);
    assert_eq!(loaded.config.translate_model, "openai/gpt-5.4-mini");
    assert_eq!(
        loaded.config.translate_extra.get("reasoning_effort"),
        Some(&Value::String("minimal".to_string()))
    );
    assert!(loaded.config.prices.get("openai/gpt-5.4-mini").is_some());
}

#[test]
fn sc_t2_apply_rollback_on_keystore_failure_and_reject_unprobed_apply() {
    let dir = TempDir::new("sc-t2");
    let original_json = "{\n  \"provider\": \"openai\",\n  \"translate_model\": \"gpt-5.4-mini\",\n  \"custom_keep\": true\n}\n";
    fs::write(dir.path().join("config.json"), original_json).expect("write initial config");

    let store = Arc::new(FailingSaveKeyStore {
        inner: MemoryKeyStore::new(),
    });
    let switch = LlmSwitch::new(None);
    let ops = Arc::new(FakeCatalogOps::new(vec![ModelInfo {
        id: "llama-3.1-8b-instant".to_string(),
        kind: ModelKind::Chat,
        price: None,
        suggested: true,
    }]));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        Arc::clone(&switch),
        None,
        ops,
    );

    // 1. SubmitKey -> Apply WITHOUT probing -> Failed ("Pass the model test first.")
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("gsk_test_groq_key_1234").unwrap(),
        provider: None,
        base_url: None,
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });

    ctrl.send(SettingsCommand::Apply);
    let unprobed = ctrl.poll();
    assert!(unprobed.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Applying,
            reason
        } if reason == "Pass the model test first."
    )));

    // 2. Probe model, then Apply -> KeyStore::save fails -> config.json rolled back identically & LlmSwitch unchanged
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Translate,
        model: "llama-3.1-8b-instant".to_string(),
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
    });

    ctrl.send(SettingsCommand::Apply);
    let failed_apply = ctrl.poll();
    assert!(failed_apply.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Applying,
            reason
        } if reason.contains("Could not save credential")
    )));

    let after_json = fs::read_to_string(dir.path().join("config.json")).expect("read rolled back");
    assert_eq!(after_json, original_json);
    assert!(!switch.available());
    assert_eq!(ctrl.status().provider, Provider::OpenAi);
}

#[test]
fn sc_t3_remove_key_falls_back_to_env_when_present_or_clears_when_absent() {
    let dir = TempDir::new("sc-t3");
    let stored_key = ApiKey::new("sk-stored-key-aaaa").unwrap();
    let env_key = ApiKey::new("sk-env-key-bbbb").unwrap();

    // Case A: Env var present -> falls back to EnvVar, LlmSwitch stays available
    let store_a = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: stored_key.clone(),
    }));
    let switch_a = LlmSwitch::new(Some(OpenAiClient::new(
        &Config::default(),
        KeySource::Static(stored_key.clone()),
    )));
    let mut ctrl_a = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::clone(&store_a) as Arc<dyn KeyStore>,
        KeySource::Static(env_key),
        Arc::clone(&switch_a),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "aaaa".to_string(),
            origin: KeyOrigin::Stored,
        }),
        Arc::new(FakeCatalogOps::new(Vec::new())),
    );

    ctrl_a.send(SettingsCommand::RemoveKey);
    let updates_a = ctrl_a.poll();
    assert_eq!(store_a.load().unwrap(), None);
    assert!(switch_a.available());
    assert!(updates_a.iter().any(|u| matches!(
        u,
        SettingsUpdate::Status(st) if st.key == Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "bbbb".to_string(),
            origin: KeyOrigin::EnvVar,
        })
    )));

    // Case B: No env var -> key becomes None, LlmSwitch becomes unavailable
    let store_b = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: stored_key.clone(),
    }));
    let switch_b = LlmSwitch::new(Some(OpenAiClient::new(
        &Config::default(),
        KeySource::Static(stored_key),
    )));
    let mut ctrl_b = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::clone(&store_b) as Arc<dyn KeyStore>,
        KeySource::Missing,
        Arc::clone(&switch_b),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "aaaa".to_string(),
            origin: KeyOrigin::Stored,
        }),
        Arc::new(FakeCatalogOps::new(Vec::new())),
    );

    ctrl_b.send(SettingsCommand::RemoveKey);
    let updates_b = ctrl_b.poll();
    assert_eq!(store_b.load().unwrap(), None);
    assert!(!switch_b.available());
    assert!(updates_b
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Status(st) if st.key.is_none())));
}

#[test]
fn sc_t4_non_blocking_send_and_superseding_submit_key_discards_stale_result() {
    let dir = TempDir::new("sc-t4");
    let store = Arc::new(MemoryKeyStore::new());
    let switch = LlmSwitch::new(None);
    let ops = Arc::new(
        FakeCatalogOps::new(vec![ModelInfo {
            id: "gpt-5.4-mini".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: true,
        }])
        .with_list_delay(Duration::from_millis(600)),
    );

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        switch,
        None,
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    );

    // send() must return immediately even though list_models sleeps 600ms (SC-1 / SC-T4)
    let started = Instant::now();
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-first-key-1111").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "send() must never block on network work; took {:?}",
        started.elapsed()
    );

    // Wait briefly so worker picks up first job, then supersede with second SubmitKey
    thread::sleep(Duration::from_millis(50));
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-second-key-2222").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });

    // Poll until Models arrives; ONLY the second key ("2222") may appear, NEVER "1111"!
    let updates = poll_until(&mut ctrl, Duration::from_secs(3), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    let models_events: Vec<&str> = updates
        .iter()
        .filter_map(|u| match u {
            SettingsUpdate::Models { last4, .. } => Some(last4.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(models_events, vec!["2222"]);
}

#[test]
fn c_t5_and_sc5_undetectable_key_sends_no_requests_and_same_provider_preserves_model() {
    let dir = TempDir::new("sc-5");
    let store = Arc::new(MemoryKeyStore::new());
    let switch = LlmSwitch::new(None);
    let ops = Arc::new(FakeCatalogOps::new(vec![
        ModelInfo {
            id: "gpt-5.4-mini".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: true,
        },
        ModelInfo {
            id: "gpt-4.1".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        },
    ]));

    let cfg = Config {
        provider: Provider::OpenAi,
        translate_model: "gpt-4.1".to_string(),
        ..Config::default()
    };

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        cfg,
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        switch,
        None,
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    );

    // C-T5: Undetectable prefix with provider=None -> immediate Failed, ZERO catalog calls
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("xyz-unknown-prefix-1234").unwrap(),
        provider: None,
        base_url: None,
    });
    let failed_detect = ctrl.poll();
    assert!(failed_detect.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Listing,
            ..
        }
    )));
    assert_eq!(ops.list_call_count(), 0);

    // C-T5: Custom http://example.com -> immediate Failed, ZERO catalog calls
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("my-custom-key-1234").unwrap(),
        provider: Some(Provider::Custom),
        base_url: Some("http://example.com/v1".to_string()),
    });
    let failed_url = ctrl.poll();
    assert!(failed_url.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Listing,
            ..
        }
    )));
    assert_eq!(ops.list_call_count(), 0);

    // SC-5: Replacing key on same provider (OpenAi) keeps configured "gpt-4.1" as suggested
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-new-openai-key-9999").unwrap(),
        provider: None,
        base_url: None,
    });
    let updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    let chat = updates
        .into_iter()
        .find_map(|u| match u {
            SettingsUpdate::Models { chat, .. } => Some(chat),
            _ => None,
        })
        .expect("models update");
    assert_eq!(chat[0].id, "gpt-4.1");
    assert!(chat[0].suggested);
    assert!(!chat[1].suggested);
}

struct PriceFakeCatalogOps {
    catalog: Mutex<ModelCatalog>,
    public_prices: Mutex<Result<PriceTable, CatalogError>>,
    public_fetch_calls: AtomicUsize,
}

impl PriceFakeCatalogOps {
    fn new(chat: Vec<ModelInfo>, public_prices: Result<PriceTable, CatalogError>) -> Self {
        Self {
            catalog: Mutex::new(ModelCatalog {
                chat,
                speech: Vec::new(),
                other_count: 0,
            }),
            public_prices: Mutex::new(public_prices),
            public_fetch_calls: AtomicUsize::new(0),
        }
    }

    fn set_public_prices(&self, res: Result<PriceTable, CatalogError>) {
        *self.public_prices.lock().unwrap() = res;
    }

    fn public_fetch_count(&self) -> usize {
        self.public_fetch_calls.load(Ordering::SeqCst)
    }
}

impl CatalogOps for PriceFakeCatalogOps {
    fn list_models(
        &self,
        _provider: Provider,
        _base: &str,
        _key: &ApiKey,
    ) -> Result<ModelCatalog, CatalogError> {
        Ok(self.catalog.lock().unwrap().clone())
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
            latency_ms: 150,
            extra: BTreeMap::new(),
        })
    }

    fn fetch_public_prices(&self) -> Result<PriceTable, CatalogError> {
        self.public_fetch_calls.fetch_add(1, Ordering::SeqCst);
        self.public_prices.lock().unwrap().clone()
    }
}

#[test]
fn pt4_price_priority_order_and_public_cache_retry_semantics() {
    let dir = TempDir::new("pt4-priority");
    let store = Arc::new(MemoryKeyStore::new());
    let switch = LlmSwitch::new(None);

    let cfg_mini_price = Price {
        input: 0.15,
        cached_input: 0.075,
        output: 0.60,
    };
    let pub_mini_price = Price {
        input: 0.20,
        cached_input: 0.10,
        output: 0.80,
    };
    let pub_4o_price = Price {
        input: 2.50,
        cached_input: 1.25,
        output: 10.00,
    };

    let mut cfg = Config::default();
    cfg.prices.insert("gpt-4o-mini", cfg_mini_price);

    let mut pub_table = PriceTable::new();
    pub_table.insert("openai/gpt-4o-mini", pub_mini_price);
    pub_table.insert("openai/gpt-4o", pub_4o_price);

    // Start with failing public fetch to verify P-4: list still opens without notice, and retries next time.
    let ops = Arc::new(PriceFakeCatalogOps::new(
        vec![
            ModelInfo {
                id: "gpt-5.4-mini".to_string(),
                kind: ModelKind::Chat,
                price: Some(Price {
                    input: 0.75,
                    cached_input: 0.075,
                    output: 4.5,
                }),
                suggested: true,
            },
            ModelInfo {
                id: "gpt-4o-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "gpt-4o".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "unlisted-model".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ],
        Err(CatalogError::Network("offline".to_string())),
    ));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        cfg,
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        switch,
        None,
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    );

    // First list: public fetch fails -> list still succeeds with config/default prices, no Failed event.
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-openai-test-key-1111").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });
    let first_updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert!(!first_updates
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Failed { .. })));
    assert_eq!(ops.public_fetch_count(), 1);
    let first_chat = first_updates
        .into_iter()
        .find_map(|u| match u {
            SettingsUpdate::Models { chat, .. } => Some(chat),
            _ => None,
        })
        .expect("first models");
    assert_eq!(
        first_chat
            .iter()
            .find(|m| m.id == "gpt-4o-mini")
            .unwrap()
            .price,
        Some(cfg_mini_price)
    );
    assert_eq!(
        first_chat.iter().find(|m| m.id == "gpt-4o").unwrap().price,
        None
    );

    // Second list after public fetch recovers: retries once and caches result.
    ops.set_public_prices(Ok(pub_table));
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-openai-test-key-2222").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });
    let second_updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert_eq!(ops.public_fetch_count(), 2);
    let second_chat = second_updates
        .into_iter()
        .find_map(|u| match u {
            SettingsUpdate::Models { chat, .. } => Some(chat),
            _ => None,
        })
        .expect("second models");
    // Step 2 (config.json) beats step 4 (public) for gpt-4o-mini.
    assert_eq!(
        second_chat
            .iter()
            .find(|m| m.id == "gpt-4o-mini")
            .unwrap()
            .price,
        Some(cfg_mini_price)
    );
    // Step 3 (built-in default) for gpt-5.4-mini.
    assert_eq!(
        second_chat
            .iter()
            .find(|m| m.id == "gpt-5.4-mini")
            .unwrap()
            .price,
        Some(Price {
            input: 0.75,
            cached_input: 0.075,
            output: 4.5,
        })
    );
    // Step 4 (public catalog) for gpt-4o.
    assert_eq!(
        second_chat.iter().find(|m| m.id == "gpt-4o").unwrap().price,
        Some(pub_4o_price)
    );
    // Step 5 (none) for unlisted-model.
    assert_eq!(
        second_chat
            .iter()
            .find(|m| m.id == "unlisted-model")
            .unwrap()
            .price,
        None
    );

    // Third list: cached public prices reused (no additional fetch!).
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-openai-test-key-3333").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert_eq!(ops.public_fetch_count(), 2);

    // Groq does not use public prices even if cache is populated.
    let groq_ops = Arc::new(PriceFakeCatalogOps::new(
        vec![ModelInfo {
            id: "llama-3.1-8b-instant".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: true,
        }],
        Ok(PriceTable::new()),
    ));
    let mut groq_ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        None,
        Arc::clone(&groq_ops) as Arc<dyn CatalogOps>,
    );
    groq_ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("gsk_groq_key_123456").unwrap(),
        provider: None,
        base_url: None,
    });
    let groq_updates = poll_until(&mut groq_ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert_eq!(groq_ops.public_fetch_count(), 0);
    let groq_chat = groq_updates
        .into_iter()
        .find_map(|u| match u {
            SettingsUpdate::Models { chat, .. } => Some(chat),
            _ => None,
        })
        .expect("groq models");
    assert_eq!(groq_chat[0].price, None);
}

#[test]
fn pt5_apply_persists_missing_prices_only_preserves_existing_and_openrouter() {
    let dir = TempDir::new("pt5-apply-prices");
    let existing_custom_price = Price {
        input: 9.99,
        cached_input: 1.11,
        output: 19.99,
    };
    let pub_mini_price = Price {
        input: 0.15,
        cached_input: 0.075,
        output: 0.60,
    };
    let pub_4o_price = Price {
        input: 2.50,
        cached_input: 1.25,
        output: 10.00,
    };

    // Pre-seed config.json with an explicit user price for gpt-4o only.
    fs::write(
        dir.path().join("config.json"),
        r#"{
            "provider": "openai",
            "prices": {
                "gpt-4o": {"input": 9.99, "cached_input": 1.11, "output": 19.99}
            }
        }"#,
    )
    .expect("write initial config");

    let loaded_initial = load_config(&dir.path());
    let shared_prices = SharedPriceTable::new(loaded_initial.config.prices.clone());
    let mut pub_table = PriceTable::new();
    pub_table.insert("openai/gpt-4o-mini", pub_mini_price);
    pub_table.insert("openai/gpt-4o", pub_4o_price);

    let ops = Arc::new(PriceFakeCatalogOps::new(
        vec![
            ModelInfo {
                id: "gpt-4o-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: true,
            },
            ModelInfo {
                id: "gpt-4o".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ],
        Ok(pub_table),
    ));

    let store = Arc::new(MemoryKeyStore::new());
    let switch = LlmSwitch::new(None);
    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        loaded_initial.config,
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        switch,
        None,
        ops,
    )
    .with_shared_prices(shared_prices.clone());

    let openai_key = "sk-proj-never-write-me-8888";
    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new(openai_key).unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });

    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Translate,
        model: "gpt-4o-mini".to_string(),
    });
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Reply,
        model: "gpt-4o".to_string(),
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter()
            .filter(|x| matches!(x, SettingsUpdate::Probed { .. }))
            .count()
            == 2
    });

    ctrl.send(SettingsCommand::Apply);
    let applied = ctrl.poll();
    assert!(applied
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Applied(_))));

    // Verify config.json: missing gpt-4o-mini written, existing gpt-4o untouched, no API key!
    let raw_saved = fs::read_to_string(dir.path().join("config.json")).expect("read saved config");
    assert!(!raw_saved.contains(openai_key));
    let reloaded = load_config(&dir.path()).config;
    assert_eq!(reloaded.prices.get("gpt-4o-mini"), Some(&pub_mini_price));
    assert_eq!(reloaded.prices.get("gpt-4o"), Some(&existing_custom_price));
    // P-8: SharedPriceTable updated immediately.
    assert_eq!(shared_prices.get("gpt-4o-mini"), Some(pub_mini_price));
    assert_eq!(shared_prices.get("gpt-4o"), Some(existing_custom_price));

    // OpenRouter keeps existing behavior: overwrites prices.<id> from provider catalog.
    let dir_or = TempDir::new("pt5-openrouter");
    fs::write(
        dir_or.path().join("config.json"),
        r#"{
            "provider": "openrouter",
            "prices": {
                "openai/gpt-4o-mini": {"input": 9.99, "cached_input": 9.99, "output": 9.99}
            }
        }"#,
    )
    .expect("write or config");
    let or_price = Price {
        input: 0.15,
        cached_input: 0.075,
        output: 0.60,
    };
    let or_ops = Arc::new(PriceFakeCatalogOps::new(
        vec![ModelInfo {
            id: "openai/gpt-4o-mini".to_string(),
            kind: ModelKind::Chat,
            price: Some(or_price),
            suggested: true,
        }],
        Ok(PriceTable::new()),
    ));
    let mut or_ctrl = SettingsController::with_catalog_ops(
        dir_or.path(),
        load_config(&dir_or.path()).config,
        Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        None,
        or_ops,
    );
    let or_key = "sk-or-v1-never-write-or-7777";
    or_ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new(or_key).unwrap(),
        provider: None,
        base_url: None,
    });
    let _ = poll_until(&mut or_ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    or_ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Translate,
        model: "openai/gpt-4o-mini".to_string(),
    });
    let _ = poll_until(&mut or_ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
    });
    or_ctrl.send(SettingsCommand::Apply);
    let _ = or_ctrl.poll();

    let raw_or = fs::read_to_string(dir_or.path().join("config.json")).expect("read or config");
    assert!(!raw_or.contains(or_key));
    let reloaded_or = load_config(&dir_or.path()).config;
    assert_eq!(
        reloaded_or.prices.get("openai/gpt-4o-mini"),
        Some(&or_price)
    );
}

#[test]
fn pt6_startup_backfill_runs_once_updates_live_prices_and_saves_nothing_on_failure() {
    // Case A: Successful startup backfill runs once, saves to config.json, updates SharedPriceTable,
    // and populates the cache so subsequent listing does not re-fetch.
    let dir_ok = TempDir::new("pt6-backfill-ok");
    let pub_mini = Price {
        input: 0.15,
        cached_input: 0.075,
        output: 0.60,
    };
    let mut pub_table = PriceTable::new();
    pub_table.insert("openai/gpt-4o-mini", pub_mini);

    let cfg = Config {
        provider: Provider::OpenAi,
        translate_model: "gpt-4o-mini".to_string(),
        reply_model: "gpt-4o-mini".to_string(),
        ..Config::default()
    };
    let shared_prices = SharedPriceTable::new(cfg.prices.clone());
    assert_eq!(shared_prices.get("gpt-4o-mini"), None);

    let ops_ok = Arc::new(PriceFakeCatalogOps::new(
        vec![ModelInfo {
            id: "gpt-4o-mini".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: true,
        }],
        Ok(pub_table),
    ));
    let key = ApiKey::new("sk-backfill-secret-1234").unwrap();
    let store = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: key.clone(),
    }));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir_ok.path(),
        cfg,
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: key.last4(),
            origin: KeyOrigin::Stored,
        }),
        Arc::clone(&ops_ok) as Arc<dyn CatalogOps>,
    )
    .with_shared_prices(shared_prices.clone());

    ctrl.start_price_backfill();
    ctrl.start_price_backfill(); // Second call is a no-op.

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && shared_prices.get("gpt-4o-mini").is_none() {
        let updates = ctrl.poll();
        assert!(
            updates.is_empty(),
            "backfill must not emit UI notices/errors"
        );
        thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(ops_ok.public_fetch_count(), 1);
    assert_eq!(shared_prices.get("gpt-4o-mini"), Some(pub_mini));
    let raw_ok = fs::read_to_string(dir_ok.path().join("config.json")).expect("saved config.json");
    assert!(!raw_ok.contains("sk-backfill-secret-1234"));
    assert_eq!(
        load_config(&dir_ok.path()).config.prices.get("gpt-4o-mini"),
        Some(&pub_mini)
    );

    // Subsequent Refresh reuses cached public prices (fetch count remains 1).
    ctrl.send(SettingsCommand::Refresh);
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    assert_eq!(ops_ok.public_fetch_count(), 1);

    // Case B: Failed startup backfill saves nothing and emits no errors.
    let dir_fail = TempDir::new("pt6-backfill-fail");
    let cfg_fail = Config {
        provider: Provider::OpenAi,
        translate_model: "gpt-4o-mini".to_string(),
        reply_model: "gpt-4o-mini".to_string(),
        ..Config::default()
    };
    let shared_fail = SharedPriceTable::new(cfg_fail.prices.clone());
    let ops_fail = Arc::new(PriceFakeCatalogOps::new(
        Vec::new(),
        Err(CatalogError::Network("offline".to_string())),
    ));
    let mut ctrl_fail = SettingsController::with_catalog_ops(
        dir_fail.path(),
        cfg_fail,
        Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
        KeySource::Static(key),
        LlmSwitch::new(None),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "1234".to_string(),
            origin: KeyOrigin::EnvVar,
        }),
        Arc::clone(&ops_fail) as Arc<dyn CatalogOps>,
    )
    .with_shared_prices(shared_fail.clone());

    ctrl_fail.start_price_backfill();
    let deadline_fail = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline_fail && ops_fail.public_fetch_count() == 0 {
        let updates = ctrl_fail.poll();
        assert!(updates.is_empty());
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(30));
    assert!(ctrl_fail.poll().is_empty());
    assert_eq!(ops_fail.public_fetch_count(), 1);
    assert!(!dir_fail.path().join("config.json").exists());
    assert_eq!(shared_fail.get("gpt-4o-mini"), None);
}

struct FakeDestinationLister {
    delay: Duration,
    items: Vec<Destination>,
    problems: Vec<String>,
    calls: AtomicUsize,
}

impl FakeDestinationLister {
    fn new(items: Vec<Destination>, problems: Vec<String>, delay: Duration) -> Self {
        Self {
            delay,
            items,
            problems,
            calls: AtomicUsize::new(0),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DestinationLister for FakeDestinationLister {
    fn list(&self) -> (Vec<Destination>, Vec<String>) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.delay.is_zero() {
            thread::sleep(self.delay);
        }
        (self.items.clone(), self.problems.clone())
    }
}

#[test]
fn nt8_ns1_choose_notes_model_probes_or_resets_same_as_translation_without_probing() {
    let dir = TempDir::new("nt8-ns1");
    let raw_key = "sk-notes-secret-never-save-4321";
    let api_key = ApiKey::new(raw_key).unwrap();
    let store = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: api_key.clone(),
    }));
    let switch = LlmSwitch::new(Some(OpenAiClient::new(
        &Config::default(),
        KeySource::Static(api_key.clone()),
    )));
    let ops = Arc::new(FakeCatalogOps::new(vec![ModelInfo {
        id: "gpt-6-luna".to_string(),
        kind: ModelKind::Chat,
        price: None,
        suggested: true,
    }]));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        Arc::clone(&switch),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: api_key.last4(),
            origin: KeyOrigin::Stored,
        }),
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    );

    // 1. Choose a concrete notes model -> probes ModelPurpose::Notes, Apply writes notes_model & notes_extra.
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: "gpt-6-luna".to_string(),
    });
    let probe_updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
    });
    assert!(probe_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Busy(SettingsTask::Probing(ModelPurpose::Notes))
    )));
    assert!(probe_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Probed {
            purpose: ModelPurpose::Notes,
            model,
            latency_ms: 420,
        } if model == "gpt-6-luna"
    )));
    assert_eq!(ops.probe_calls.load(Ordering::SeqCst), 1);

    ctrl.send(SettingsCommand::Apply);
    let applied = ctrl.poll();
    assert!(applied.iter().any(|u| matches!(
        u,
        SettingsUpdate::Applied(st) if st.notes_model == "gpt-6-luna"
    )));
    assert!(switch.available());

    let raw_after_set = fs::read_to_string(dir.path().join("config.json")).expect("read config");
    assert!(!raw_after_set.contains(raw_key));
    let loaded_set = load_config(&dir.path()).config;
    assert_eq!(loaded_set.notes_model, "gpt-6-luna");
    assert_eq!(
        loaded_set.notes_extra.get("reasoning_effort"),
        Some(&Value::String("minimal".to_string()))
    );

    // 2. Choose empty string ("Same as translation") -> ZERO probe calls; Apply writes ONLY notes_model: "".
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: String::new(),
    });
    let same_updates = ctrl.poll();
    assert!(!same_updates
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Busy(_))));
    assert!(same_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Probed {
            purpose: ModelPurpose::Notes,
            model,
            ..
        } if model.is_empty()
    )));
    assert_eq!(ops.probe_calls.load(Ordering::SeqCst), 1);

    ctrl.send(SettingsCommand::Apply);
    let applied_same = ctrl.poll();
    assert!(applied_same.iter().any(|u| matches!(
        u,
        SettingsUpdate::Applied(st) if st.notes_model.is_empty()
    )));
    assert_eq!(ctrl.status().notes_model, "");

    let raw_after_reset = fs::read_to_string(dir.path().join("config.json")).expect("read config");
    assert!(!raw_after_reset.contains(raw_key));
    let loaded_reset = load_config(&dir.path()).config;
    assert_eq!(loaded_reset.notes_model, "");
    // Previous notes_extra stays untouched because empty selection only writes notes_model: "".
    assert_eq!(
        loaded_reset.notes_extra.get("reasoning_effort"),
        Some(&Value::String("minimal".to_string()))
    );

    // 3. Failed probe on notes model rejects Apply.
    ops.probe_fail.store(true, Ordering::Release);
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: "missing-notes-model".to_string(),
    });
    let fail_updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Failed { .. }))
    });
    assert!(fail_updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Probing(ModelPurpose::Notes),
            ..
        }
    )));
    ctrl.send(SettingsCommand::Apply);
    let reject = ctrl.poll();
    assert!(reject.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::Applying,
            reason,
        } if reason == "Pass the model test first."
    )));
}

#[test]
fn nt8_ns2_set_notes_enabled_and_export_persist_only_target_key_and_preserve_memory_on_failure() {
    let dir = TempDir::new("nt8-ns2");
    fs::write(
        dir.path().join("config.json"),
        "{\n  \"custom_keep\": 42\n}\n",
    )
    .expect("seed config");

    let shared_notes = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: true,
    });
    let raw_key = "sk-ns2-secret-never-write-9999";
    let api_key = ApiKey::new(raw_key).unwrap();
    let store = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: api_key.clone(),
    }));
    let ops = Arc::new(FakeCatalogOps::new(Vec::new()));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: api_key.last4(),
            origin: KeyOrigin::Stored,
        }),
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    )
    .with_notes_settings(shared_notes.clone());

    // 1. SetNotesEnabled(false) -> updates config.json, SharedNotesSettings, emits Status, 0 probes.
    ctrl.send(SettingsCommand::SetNotesEnabled(false));
    let u1 = ctrl.poll();
    assert!(u1
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Status(st) if !st.notes_enabled)));
    assert!(!shared_notes.snapshot().enabled);
    assert_eq!(ops.probe_calls.load(Ordering::SeqCst), 0);

    // 2. SetExport(Obsidian) -> updates config.json, SharedNotesSettings, emits Status, preserves custom_keep.
    let obsidian = NotesExport::Obsidian {
        vault: "v-personal".to_string(),
        vault_name: "Personal".to_string(),
        folder: "RTT".to_string(),
    };
    ctrl.send(SettingsCommand::SetExport(obsidian.clone()));
    let u2 = ctrl.poll();
    assert!(u2
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Status(st) if st.notes_export == obsidian)));
    assert_eq!(shared_notes.snapshot().export, obsidian);

    let raw_cfg = fs::read_to_string(dir.path().join("config.json")).expect("read config");
    assert!(!raw_cfg.contains(raw_key));
    assert!(raw_cfg.contains("\"custom_keep\": 42"));
    let loaded = load_config(&dir.path()).config;
    assert!(!loaded.notes_enabled);
    assert_eq!(loaded.notes_export, obsidian);

    // 3. Failure (corrupt config.json) -> Failed(SavingNotes), in-memory values unchanged!
    fs::write(dir.path().join("config.json"), "{ not valid json").expect("corrupt config");
    ctrl.send(SettingsCommand::SetNotesEnabled(true));
    let err_en = ctrl.poll();
    assert!(err_en.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::SavingNotes,
            ..
        }
    )));
    assert!(!shared_notes.snapshot().enabled);
    assert!(!ctrl.status().notes_enabled);

    ctrl.send(SettingsCommand::SetExport(NotesExport::Off));
    let err_ex = ctrl.poll();
    assert!(err_ex.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::SavingNotes,
            ..
        }
    )));
    assert_eq!(shared_notes.snapshot().export, obsidian);
    assert_eq!(ctrl.status().notes_export, obsidian);
}

#[test]
fn nt8_ns3_list_destinations_runs_off_thread_and_cancel_discards_stale_result() {
    let dir = TempDir::new("nt8-ns3");
    let items = vec![
        Destination {
            export: NotesExport::Obsidian {
                vault: "v1".to_string(),
                vault_name: "Vault".to_string(),
                folder: "RTT".to_string(),
            },
            label: "Obsidian · Vault".to_string(),
        },
        Destination {
            export: NotesExport::Notion {
                parent: "p1".to_string(),
                parent_title: "Notes Hub".to_string(),
                review_db: None,
                review_db_title: None,
            },
            label: "Notion · Notes Hub".to_string(),
        },
    ];
    let problems = vec!["Notion CLI not found".to_string()];
    let lister = Arc::new(FakeDestinationLister::new(
        items.clone(),
        problems.clone(),
        Duration::from_millis(180),
    ));

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        None,
        Arc::new(FakeCatalogOps::new(Vec::new())),
    )
    .with_destination_lister(Arc::clone(&lister) as Arc<dyn DestinationLister>);

    let started = Instant::now();
    ctrl.send(SettingsCommand::ListDestinations);
    assert!(
        started.elapsed() < Duration::from_millis(80),
        "ListDestinations must not block caller thread"
    );

    let updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter()
            .any(|x| matches!(x, SettingsUpdate::Destinations { .. }))
    });
    assert!(updates
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Busy(SettingsTask::ListingDestinations))));
    assert!(updates.iter().any(|u| matches!(
        u,
        SettingsUpdate::Destinations {
            items: got_items,
            problems: got_problems,
        } if *got_items == items && *got_problems == problems
    )));
    assert_eq!(lister.call_count(), 1);

    // Cancel discards an in-flight destination listing result.
    ctrl.send(SettingsCommand::ListDestinations);
    thread::sleep(Duration::from_millis(30));
    ctrl.send(SettingsCommand::Cancel);
    let _ = ctrl.poll();
    thread::sleep(Duration::from_millis(240));
    let stale = ctrl.poll();
    assert!(!stale
        .iter()
        .any(|u| matches!(u, SettingsUpdate::Destinations { .. })));
}

#[test]
fn nt8_ns4_notes_model_follows_price_persistence_and_backfill_rules() {
    let dir = TempDir::new("nt8-ns4");
    let pub_notes_price = Price {
        input: 0.10,
        cached_input: 0.025,
        output: 0.50,
    };
    let mut pub_table = PriceTable::new();
    pub_table.insert("openai/gpt-6-luna", pub_notes_price);

    let raw_key = "sk-ns4-secret-never-write-7654";
    let api_key = ApiKey::new(raw_key).unwrap();
    let store = Arc::new(MemoryKeyStore::with_key(StoredKey {
        provider: Provider::OpenAi,
        key: api_key.clone(),
    }));
    let ops = Arc::new(PriceFakeCatalogOps::new(
        vec![ModelInfo {
            id: "gpt-6-luna".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        }],
        Ok(pub_table.clone()),
    ));
    let shared_prices = SharedPriceTable::new(PriceTable::with_defaults());

    let mut ctrl = SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: api_key.last4(),
            origin: KeyOrigin::Stored,
        }),
        Arc::clone(&ops) as Arc<dyn CatalogOps>,
    )
    .with_shared_prices(shared_prices.clone());

    // Refresh populates public_prices_cache, then Choose + Apply for Notes saves missing prices.gpt-6-luna.
    ctrl.send(SettingsCommand::Refresh);
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Models { .. }))
    });
    ctrl.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: "gpt-6-luna".to_string(),
    });
    let _ = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter().any(|x| matches!(x, SettingsUpdate::Probed { .. }))
    });
    ctrl.send(SettingsCommand::Apply);
    let _ = ctrl.poll();

    let raw_cfg = fs::read_to_string(dir.path().join("config.json")).expect("read config");
    assert!(!raw_cfg.contains(raw_key));
    assert_eq!(shared_prices.get("gpt-6-luna"), Some(pub_notes_price));
    let reloaded = load_config(&dir.path()).config;
    assert_eq!(reloaded.prices.get("gpt-6-luna"), Some(&pub_notes_price));

    // Startup backfill also triggers when only custom notes_model lacks a local price.
    let dir_bf = TempDir::new("nt8-ns4-backfill");
    let cfg_bf = Config {
        provider: Provider::OpenAi,
        notes_model: "gpt-6-luna".to_string(),
        ..Config::default()
    };
    let shared_bf = SharedPriceTable::new(cfg_bf.prices.clone());
    let ops_bf = Arc::new(PriceFakeCatalogOps::new(Vec::new(), Ok(pub_table)));
    let mut ctrl_bf = SettingsController::with_catalog_ops(
        dir_bf.path(),
        cfg_bf,
        Arc::new(MemoryKeyStore::with_key(StoredKey {
            provider: Provider::OpenAi,
            key: api_key.clone(),
        })) as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        Some(KeyHint {
            provider: Provider::OpenAi,
            last4: api_key.last4(),
            origin: KeyOrigin::Stored,
        }),
        Arc::clone(&ops_bf) as Arc<dyn CatalogOps>,
    )
    .with_shared_prices(shared_bf.clone());

    ctrl_bf.start_price_backfill();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && shared_bf.get("gpt-6-luna").is_none() {
        let _ = ctrl_bf.poll();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(shared_bf.get("gpt-6-luna"), Some(pub_notes_price));
    assert_eq!(
        load_config(&dir_bf.path()).config.prices.get("gpt-6-luna"),
        Some(&pub_notes_price)
    );
}

// ---- M5: Soniox key and native translation

#[derive(Default)]
struct MemorySonioxStore {
    key: Mutex<Option<SecretText>>,
    failing: AtomicBool,
}

impl MemorySonioxStore {
    fn write(&self, key: Option<SecretText>) -> Result<(), String> {
        if self.failing.load(Ordering::SeqCst) {
            return Err("store locked".to_string());
        }
        *self.key.lock().unwrap() = key;
        Ok(())
    }
}

impl SonioxKeyStore for MemorySonioxStore {
    fn load(&self) -> Result<Option<SecretText>, String> {
        Ok(self.key.lock().unwrap().clone())
    }

    fn save(&self, key: &SecretText) -> Result<(), String> {
        self.write(Some(key.clone()))
    }

    fn delete(&self) -> Result<(), String> {
        self.write(None)
    }
}

fn offline_controller(dir: &TempDir) -> SettingsController {
    SettingsController::with_catalog_ops(
        dir.path(),
        Config::default(),
        Arc::new(MemoryKeyStore::new()) as Arc<dyn KeyStore>,
        KeySource::Missing,
        LlmSwitch::new(None),
        None,
        Arc::new(FakeCatalogOps::new(Vec::new())) as Arc<dyn CatalogOps>,
    )
}

fn only_status(ctrl: &mut SettingsController) -> SettingsStatus {
    match ctrl.poll().as_slice() {
        [SettingsUpdate::Status(status)] => status.clone(),
        other => panic!("expected one Status, got {other:?}"),
    }
}

fn assert_soniox_failure(ctrl: &mut SettingsController) {
    assert!(matches!(
        ctrl.poll().as_slice(),
        [SettingsUpdate::Failed {
            task: SettingsTask::SavingSoniox,
            ..
        }]
    ));
}

#[test]
fn m5_soniox_key_is_saved_shared_and_falls_back_to_the_environment_on_removal() {
    let dir = TempDir::new("m5-key");
    let store = Arc::new(MemorySonioxStore::default());
    let shared = SharedSonioxKey::default();
    let initial = SonioxKeyHint {
        last4: "0000".to_string(),
        origin: KeyOrigin::EnvVar,
    };
    let mut ctrl = offline_controller(&dir).with_soniox_key_store(
        store.clone(),
        shared.clone(),
        Some(initial.clone()),
    );
    assert_eq!(ctrl.status().soniox_key, Some(initial));

    let key = SecretText::new("  soniox-stored-1234 ").unwrap();
    ctrl.send(SettingsCommand::SetSonioxKey(key.clone()));
    let saved = SonioxKeyHint {
        last4: "1234".to_string(),
        origin: KeyOrigin::Stored,
    };
    assert_eq!(only_status(&mut ctrl).soniox_key, Some(saved.clone()));
    assert_eq!(store.load().unwrap(), Some(key.clone()));
    assert_eq!(shared.get(), (1, Some(key.clone())));

    // A store that refuses changes nothing.
    store.failing.store(true, Ordering::SeqCst);
    let other = SecretText::new("soniox-other-5678").unwrap();
    ctrl.send(SettingsCommand::SetSonioxKey(other));
    assert_soniox_failure(&mut ctrl);
    ctrl.send(SettingsCommand::RemoveSonioxKey);
    assert_soniox_failure(&mut ctrl);
    assert_eq!(shared.get(), (1, Some(key)));
    assert_eq!(ctrl.status().soniox_key, Some(saved));
    store.failing.store(false, Ordering::SeqCst);

    // The only test in this binary that touches the variable.
    std::env::set_var("SONIOX_API_KEY", "soniox-env-9876");
    ctrl.send(SettingsCommand::RemoveSonioxKey);
    let hint = only_status(&mut ctrl).soniox_key.unwrap();
    assert_eq!(
        (hint.last4.as_str(), hint.origin),
        ("9876", KeyOrigin::EnvVar)
    );
    assert_eq!(store.load().unwrap(), None);
    assert_eq!(shared.get(), (2, SecretText::new("soniox-env-9876")));

    std::env::remove_var("SONIOX_API_KEY");
    ctrl.send(SettingsCommand::RemoveSonioxKey);
    assert_eq!(only_status(&mut ctrl).soniox_key, None);
    assert_eq!(shared.get(), (3, None));
}

#[test]
fn m5_native_translate_switch_updates_config_flag_and_status() {
    let dir = TempDir::new("m5-native");
    let config_path = dir.path().join("config.json");
    fs::write(&config_path, "{\"custom_keep\": 42}").unwrap();
    let flag = Arc::new(AtomicBool::new(true));
    let mut ctrl = offline_controller(&dir).with_soniox_native_flag(flag.clone());
    assert!(ctrl.status().soniox_native_translate);

    for on in [false, true, false] {
        ctrl.send(SettingsCommand::SetSonioxNativeTranslate(on));
        assert_eq!(only_status(&mut ctrl).soniox_native_translate, on);
        assert_eq!(flag.load(Ordering::SeqCst), on);
        let saved: Value =
            serde_json::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
        assert_eq!(saved["soniox_native_translate"], Value::Bool(on));
        assert_eq!(saved["custom_keep"], 42);
    }

    fs::write(&config_path, "{ broken").unwrap();
    ctrl.send(SettingsCommand::SetSonioxNativeTranslate(true));
    assert_soniox_failure(&mut ctrl);
    assert!(!ctrl.status().soniox_native_translate);
    assert!(!flag.load(Ordering::SeqCst));
}

fn list_sessions(tab: CoachTab, offset: usize, refresh: bool) -> SettingsCommand {
    SettingsCommand::ListCliSessions {
        tab,
        offset,
        limit: 25,
        refresh,
    }
}

struct SessionLister {
    calls: AtomicUsize,
    started: std::sync::mpsc::Sender<CancelToken>,
}

impl CliSessionLister for SessionLister {
    fn list_page(
        &self,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
        cancel: &CancelToken,
    ) -> CliSessionPage {
        assert_eq!(thread::current().name(), Some("rtt-settings-worker"));
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(limit, 25);
        assert_eq!(
            (tab, offset, refresh),
            [
                (CoachTab::Claude, 0, false),
                (CoachTab::Seats, 25, true),
                (CoachTab::Agy, 25, false),
                (CoachTab::Codex, 0, false),
            ][call]
        );
        self.started.send(cancel.clone()).unwrap();
        if call != 2 {
            let start = Instant::now();
            while !cancel.is_cancelled() && start.elapsed() < Duration::from_secs(2) {
                thread::sleep(Duration::from_millis(1));
            }
        }
        // Return a row even after cancellation to exercise the receiver's generation check.
        let item = CliSessionCandidate {
            agent: tab.agent().unwrap_or(CliAgentKind::Claude),
            session_id: call.to_string(),
            session_path: None,
            cwd: None,
            safe_label: "folder".into(),
            title: "preview".into(),
            updated_ms: 123,
            stackbite_seat: None,
        };
        CliSessionPage {
            tab,
            offset: if refresh { 0 } else { offset },
            next_offset: 26,
            total: 26,
            has_more: false,
            items: vec![item],
            problems: vec![format!("problem {call}")],
            seat_tags: None,
        }
    }
}

#[test]
fn discovery_refresh_cancel_and_drop_stop_workers_and_filter_stale_rows() {
    let dir = TempDir::new("discovery");
    let (started, rx) = std::sync::mpsc::channel();
    let mut ctrl = offline_controller(&dir).with_cli_session_lister(Arc::new(SessionLister {
        started,
        calls: AtomicUsize::new(0),
    }));
    let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
    ctrl.send(list_sessions(CoachTab::Claude, 0, false));
    let first = next();
    assert!(matches!(
        ctrl.poll().as_slice(),
        [SettingsUpdate::Busy(SettingsTask::ListingCliSessions)]
    ));
    ctrl.send(list_sessions(CoachTab::Seats, 25, true));
    assert!(first.is_cancelled());
    let second = next();
    assert!(!second.is_cancelled());
    assert!(matches!(
        ctrl.poll().as_slice(),
        [SettingsUpdate::Busy(SettingsTask::ListingCliSessions)]
    ));
    ctrl.send(SettingsCommand::Cancel);
    assert!(second.is_cancelled());
    ctrl.send(list_sessions(CoachTab::Agy, 25, false));
    let third = next();
    assert!(!third.is_cancelled());
    let updates = poll_until(&mut ctrl, Duration::from_secs(2), |u| {
        u.iter()
            .any(|e| matches!(e, SettingsUpdate::CliSessions(_)))
    });
    assert!(matches!(updates.as_slice(), [
        SettingsUpdate::Status(_),
        SettingsUpdate::Busy(SettingsTask::ListingCliSessions),
        SettingsUpdate::CliSessions(CliSessionPage { tab: CoachTab::Agy, offset: 25, next_offset: 26, total: 26, has_more: false, items, problems, seat_tags: None })
    ] if items.len() == 1 && items[0].session_id == "2" && problems == &["problem 2"]));
    ctrl.send(list_sessions(CoachTab::Codex, 0, false));
    let last = next();
    drop(ctrl);
    assert!(last.is_cancelled());
}

fn coach(agent: CliAgentKind, id: &str) -> ReplyBackend {
    ReplyBackend::CliSession {
        agent,
        session_id: id.into(),
        session_path: None,
        cwd: None,
        label: "folder".into(),
        tool_mode: CliToolMode::NoTools,
    }
}

fn expect_failed_save(ctrl: &mut SettingsController, target: ReplyBackend) {
    ctrl.send(SettingsCommand::SetReplyBackend(target));
    assert!(matches!(ctrl.poll().as_slice(), [
        SettingsUpdate::Failed { task: SettingsTask::SavingReplyBackend, reason }
    ] if !reason.is_empty()));
}

#[test]
fn coach_status_follows_live_override_and_persistence_precedes_activation() {
    let dir = TempDir::new("reply-backend");
    let path = dir.path().join("config.json");
    let shared = SharedReplyBackend::default();
    let mut ctrl = offline_controller(&dir).with_reply_backend(shared.clone());
    let one_shot = coach(CliAgentKind::Claude, "once");
    shared.set(one_shot.clone());
    assert_eq!(ctrl.status().reply_backend, one_shot);
    assert!(!path.exists());

    fs::write(&path, r#"{"other":17}"#).unwrap();
    let selected = coach(CliAgentKind::OpenCode, "saved");
    ctrl.send(SettingsCommand::SetReplyBackend(selected.clone()));
    assert_eq!(only_status(&mut ctrl).reply_backend, selected);
    assert_eq!(shared.get(), selected);
    assert_eq!(load_config(&dir.path()).config.reply_backend, selected);
    let saved = fs::read(&path).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&saved).unwrap()["other"],
        17
    );

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    expect_failed_save(&mut ctrl, ReplyBackend::Api);
    assert_eq!(shared.get(), selected);
    assert_eq!(ctrl.status().reply_backend, selected);
    fs::remove_dir(&path).unwrap();
    fs::write(&path, saved).unwrap();
    ctrl.send(SettingsCommand::SetReplyBackend(ReplyBackend::Api));
    assert_eq!(only_status(&mut ctrl).reply_backend, ReplyBackend::Api);
    assert_eq!(shared.get(), ReplyBackend::Api);
    assert_eq!(
        load_config(&dir.path()).config.reply_backend,
        ReplyBackend::Api
    );
}

#[test]
fn invalid_coaches_cannot_replace_saved_selection() {
    let dir = TempDir::new("invalid-coach");
    let mut ctrl = offline_controller(&dir);
    let saved = coach(CliAgentKind::Claude, "valid");
    ctrl.send(SettingsCommand::SetReplyBackend(saved.clone()));
    assert_eq!(only_status(&mut ctrl).reply_backend, saved);
    for invalid in [
        coach(CliAgentKind::Claude, " "),
        coach(CliAgentKind::Claude, " last "),
        coach(CliAgentKind::Codex, "unsupported-tools"),
        coach(CliAgentKind::Agy, "unsupported-tools"),
        coach(CliAgentKind::Pi, "missing-path"),
    ] {
        expect_failed_save(&mut ctrl, invalid);
        assert_eq!(ctrl.status().reply_backend, saved);
        assert_eq!(load_config(&dir.path()).config.reply_backend, saved);
    }
}

#[test]
fn set_reply_backend_cancels_in_flight_discovery_on_both_success_and_failure() {
    use std::sync::mpsc;

    struct BlockingLister {
        started: mpsc::Sender<rtt_core::CancelToken>,
        release: Arc<Mutex<Option<mpsc::Receiver<()>>>>,
    }

    impl CliSessionLister for BlockingLister {
        fn list_page(
            &self,
            tab: CoachTab,
            offset: usize,
            _: usize,
            _: bool,
            cancel: &CancelToken,
        ) -> CliSessionPage {
            let _ = self.started.send(cancel.clone());
            let release = self.release.lock().unwrap().take();
            if let Some(rx) = release {
                let _ = rx.recv_timeout(Duration::from_secs(2));
            }
            CliSessionPage {
                tab,
                offset,
                next_offset: 0,
                total: 0,
                has_more: false,
                items: vec![],
                problems: vec!["late".into()],
                seat_tags: None,
            }
        }
    }

    // 1. Success path cancels active discovery and drops late results.
    let dir = TempDir::new("cancel-disc-ok");
    let (start_tx, start_rx) = mpsc::channel();
    let (rel_tx, rel_rx) = mpsc::channel();
    let lister = Arc::new(BlockingLister {
        started: start_tx,
        release: Arc::new(Mutex::new(Some(rel_rx))),
    });
    let mut ctrl = offline_controller(&dir).with_cli_session_lister(lister);
    ctrl.send(list_sessions(CoachTab::Seats, 0, true));
    let token = start_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!token.is_cancelled());
    ctrl.send(SettingsCommand::SetReplyBackend(ReplyBackend::Api));
    assert!(token.is_cancelled());
    let _ = rel_tx.send(());
    thread::sleep(Duration::from_millis(50));
    let updates = ctrl.poll();
    assert!(!updates
        .iter()
        .any(|u| matches!(u, SettingsUpdate::CliSessions(_))));

    // 2. Failure path also cancels active discovery.
    let (start_tx2, start_rx2) = mpsc::channel();
    let (rel_tx2, rel_rx2) = mpsc::channel();
    let lister2 = Arc::new(BlockingLister {
        started: start_tx2,
        release: Arc::new(Mutex::new(Some(rel_rx2))),
    });
    let mut ctrl2 = offline_controller(&dir).with_cli_session_lister(lister2);
    ctrl2.send(list_sessions(CoachTab::Seats, 0, true));
    let token2 = start_rx2.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!token2.is_cancelled());
    ctrl2.send(SettingsCommand::SetReplyBackend(coach(
        CliAgentKind::Codex,
        "unsupported-tools",
    )));
    assert!(token2.is_cancelled());
    let _ = rel_tx2.send(());
    thread::sleep(Duration::from_millis(50));
    let updates2 = ctrl2.poll();
    assert!(updates2.iter().any(|u| matches!(
        u,
        SettingsUpdate::Failed {
            task: SettingsTask::SavingReplyBackend,
            ..
        }
    )));
    assert!(!updates2
        .iter()
        .any(|u| matches!(u, SettingsUpdate::CliSessions(_))));
}

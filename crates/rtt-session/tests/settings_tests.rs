//! Tests for `SettingsController` covering `onboard-plan` SC-T1..SC-T4, SC-5, and C-T5.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    Config, KeyOrigin, Lang, LlmAvailability, ModelInfo, ModelKind, ModelPurpose, Price, Provider,
    SecretText,
};
use rtt_llm::catalog::{CatalogError, ModelCatalog, Probe};
use rtt_llm::{
    ApiKey, KeySource, KeyStore, KeyStoreError, LlmSwitch, MemoryKeyStore, OpenAiClient, StoredKey,
};
use rtt_session::settings::CatalogOps;
use rtt_session::SettingsController;
use rtt_session_core::{KeyHint, SettingsBackend, SettingsCommand, SettingsTask, SettingsUpdate};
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

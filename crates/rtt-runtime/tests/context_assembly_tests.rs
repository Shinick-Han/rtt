//! M1-T5: `glossary.json` and `context_hint` assembly wiring (`docs/m1-context-plan.md` M1-C5).
//! M2-T6: Obsidian vault context resolution and delivery (`docs/m2-obsidian-rag-plan.md` M2-C6).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Config, FixedAvailability, GlossaryEntry,
    NotesExport, Phase, PromptContext, SentenceId, SentenceUpdate, SourceStatus, StopToken,
    Timestamp, UiCommand, VaultContextSource, VaultGlossaryLoad,
};
use rtt_llm::{KeySource, MemoryKeyStore};
use rtt_runtime::assembly::{build_obsidian_context_source, prepare_assembly, AssembledRuntime};
use rtt_runtime::SharedEngineGate;
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplayRecord,
    ReplaySource,
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_ctx_assembly_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn once_replay_factory(
    records: Vec<ReplayRecord>,
) -> Box<dyn Fn() -> Box<dyn CaptionSource> + Send> {
    let slot = Arc::new(Mutex::new(Some(records)));
    Box::new(move || {
        let batch = slot
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_default();
        Box::new(ReplaySource::new(batch, ReplayMode::Immediate))
    })
}

#[test]
fn prepare_assembly_feeds_glossary_and_in_memory_topic_into_translation_requests() {
    let data_dir = unique_temp_dir("glossary_topic");
    let config_raw = r#"{"partial_translation": false, "context_hint": "Weekly sync"}"#;
    fs::write(data_dir.join("config.json"), config_raw).expect("write config.json");
    fs::write(
        data_dir.join("glossary.json"),
        "\u{feff}[\"Stackbite\", {\"term\": \"RTT\", \"aliases\": [\"are tee tee\"]}, 42]",
    )
    .expect("write glossary.json");

    let mut prepared = prepare_assembly(&data_dir, &MemoryKeyStore::new(), KeySource::Missing);
    let expected_glossary = vec![
        GlossaryEntry {
            term: "Stackbite".to_string(),
            aliases: Vec::new(),
            note: None,
        },
        GlossaryEntry {
            term: "RTT".to_string(),
            aliases: vec!["are tee tee".to_string()],
            note: None,
        },
    ];
    assert_eq!(prepared.assembly.config.context_hint, "Weekly sync");
    assert_eq!(prepared.assembly.glossary, expected_glossary);
    assert!(
        prepared
            .assembly
            .startup_notices
            .iter()
            .any(|n| n.contains("glossary.json entry #3")),
        "malformed glossary entry notice expected: {:?}",
        prepared.assembly.startup_notices
    );

    // `rtt --topic` replaces context_hint in memory only.
    prepared.assembly.config.context_hint = "Launch review".to_string();
    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("ok");
    prepared.assembly.translator = translator.clone();
    prepared.assembly.reply_suggester = Arc::new(FakeReplySuggester::new());
    prepared.assembly.llm_available = Arc::new(FixedAvailability(true));
    prepared.assembly.clock = Arc::new(ManualClock::new(base_ts));
    let ui = Arc::new(RecordingUiSink::new());
    let records = vec![
        ReplayRecord {
            t_ms: 0,
            event: CaptionEvent::Status(SourceStatus::Ready),
        },
        ReplayRecord {
            t_ms: 10,
            event: CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(1),
                text: "Stack byte ships on Friday.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10),
            }),
        },
    ];

    let (runtime, cmd_sink) = AssembledRuntime::start_gated_with_prices(
        prepared.assembly,
        once_replay_factory(records),
        ui.clone(),
        Arc::new(SharedEngineGate::default()),
        prepared.shared_prices,
    )
    .expect("start assembled runtime");
    assert!(wait_until(Duration::from_secs(3), || {
        translator.call_count() >= 1
    }));
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let _ = runtime.shutdown();

    assert_eq!(
        translator.requests()[0].prompt_context,
        Some(PromptContext {
            topic: Some("Launch review".to_string()),
            notes: Vec::new(),
            glossary: expected_glossary,
            background: Vec::new(),
        })
    );
    assert!(ui
        .notices()
        .iter()
        .any(|n| n.contains("glossary.json entry #3")));
    assert_eq!(
        fs::read_to_string(data_dir.join("config.json")).expect("read config.json"),
        config_raw
    );

    let _ = fs::remove_dir_all(&data_dir);
}

fn entry(term: &str, aliases: &[&str]) -> GlossaryEntry {
    GlossaryEntry {
        term: term.to_string(),
        aliases: aliases.iter().map(|a| (*a).to_string()).collect(),
        note: None,
    }
}

#[test]
fn build_obsidian_context_source_follows_cli_config_and_export_vault_priority() {
    // Only resolution is exercised: `ObsidianContextSource` runs no CLI until queried.
    let mut config = Config::default();
    assert!(build_obsidian_context_source(&config, None).is_none());
    assert!(build_obsidian_context_source(&config, Some("Work")).is_some());

    config.notes_export = NotesExport::Obsidian {
        vault: "Agent-Knowledge".to_string(),
        vault_name: "Agent-Knowledge".to_string(),
        folder: "RTT".to_string(),
    };
    assert!(build_obsidian_context_source(&config, None).is_some());
    assert!(build_obsidian_context_source(&config, Some("OFF")).is_none());

    config.context_vault = "off".to_string();
    assert!(build_obsidian_context_source(&config, None).is_none());
    assert!(build_obsidian_context_source(&config, Some("Work")).is_some());

    config.notes_export = NotesExport::Off;
    config.context_vault = "Work".to_string();
    assert!(build_obsidian_context_source(&config, None).is_some());
}

#[test]
fn prepare_assembly_resolves_context_vault_and_cli_override_stays_in_memory() {
    let data_dir = unique_temp_dir("vault_resolve");
    let no_vault = prepare_assembly(&data_dir, &MemoryKeyStore::new(), KeySource::Missing);
    assert!(no_vault.assembly.vault_context.is_none());

    let config_raw = r#"{"context_vault": "Agent-Knowledge"}"#;
    fs::write(data_dir.join("config.json"), config_raw).expect("write config.json");
    let mut prepared = prepare_assembly(&data_dir, &MemoryKeyStore::new(), KeySource::Missing);
    assert_eq!(prepared.assembly.config.context_vault, "Agent-Knowledge");
    assert!(prepared.assembly.vault_context.is_some());

    // `rtt --vault off` replaces the source in memory exactly as `run_tui_app` does.
    prepared.assembly.vault_context =
        build_obsidian_context_source(&prepared.assembly.config, Some("off"));
    assert!(prepared.assembly.vault_context.is_none());
    assert_eq!(prepared.assembly.config.context_vault, "Agent-Knowledge");
    assert_eq!(
        fs::read_to_string(data_dir.join("config.json")).expect("read config.json"),
        config_raw
    );

    let _ = fs::remove_dir_all(&data_dir);
}

struct FakeVault {
    entries: Vec<GlossaryEntry>,
    searches: Mutex<Vec<Vec<String>>>,
}

impl FakeVault {
    fn searches(&self) -> Vec<Vec<String>> {
        self.searches.lock().expect("searches lock").clone()
    }
}

impl VaultContextSource for FakeVault {
    fn load_glossary(&self) -> VaultGlossaryLoad {
        VaultGlossaryLoad {
            entries: self.entries.clone(),
            notice: None,
        }
    }

    fn search_background(&self, terms: &[String]) -> Vec<String> {
        self.searches
            .lock()
            .expect("searches lock")
            .push(terms.to_vec());
        vec!["[Roadmap] Stackbite ships on Friday after QA sign-off.".to_string()]
    }
}

/// Emits one closed caption only after the vault warm-up search ran, so the translation
/// request is built with the background excerpt already applied.
struct AfterVaultSearchSource {
    vault: Arc<FakeVault>,
    at: Timestamp,
}

impl CaptionSource for AfterVaultSearchSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        sink(CaptionEvent::Status(SourceStatus::Ready));
        assert!(wait_until(Duration::from_secs(3), || {
            !self.vault.searches().is_empty()
        }));
        // The search result reaches the pipeline right after `search_background` returns.
        std::thread::sleep(Duration::from_millis(100));
        sink(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(1),
            text: "Stack byte ships on Friday.".to_string(),
            phase: Phase::Closed,
            at: self.at,
        }));
        while !stop.is_stopped() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn vault_glossary_and_background_reach_translation_requests_through_assembly() {
    let data_dir = unique_temp_dir("vault_delivery");
    fs::write(
        data_dir.join("config.json"),
        r#"{"partial_translation": false, "context_hint": "Stackbite launch"}"#,
    )
    .expect("write config.json");
    fs::write(data_dir.join("glossary.json"), r#"["RTT"]"#).expect("write glossary.json");

    let mut prepared = prepare_assembly(&data_dir, &MemoryKeyStore::new(), KeySource::Missing);
    assert!(prepared.assembly.vault_context.is_none());
    let vault = Arc::new(FakeVault {
        entries: vec![entry("Roadmap", &[]), entry("Stackbite", &["stack byte"])],
        searches: Mutex::new(Vec::new()),
    });
    prepared.assembly.vault_context = Some(Arc::clone(&vault) as Arc<dyn VaultContextSource>);

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("ok");
    prepared.assembly.translator = translator.clone();
    prepared.assembly.reply_suggester = Arc::new(FakeReplySuggester::new());
    prepared.assembly.llm_available = Arc::new(FixedAvailability(true));
    prepared.assembly.clock = Arc::new(ManualClock::new(base_ts));
    let source_vault = Arc::clone(&vault);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        Box::new(AfterVaultSearchSource {
            vault: Arc::clone(&source_vault),
            at: base_ts.add_ms(10),
        })
    });

    let (runtime, cmd_sink) = AssembledRuntime::start_gated_with_prices(
        prepared.assembly,
        make_source,
        Arc::new(RecordingUiSink::new()),
        Arc::new(SharedEngineGate::default()),
        prepared.shared_prices,
    )
    .expect("start assembled runtime");
    assert!(wait_until(Duration::from_secs(5), || {
        translator.call_count() >= 1
    }));
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let _ = runtime.shutdown();

    assert!(vault.searches()[0].contains(&"Stackbite".to_string()));
    assert_eq!(
        translator.requests()[0].prompt_context,
        Some(PromptContext {
            topic: Some("Stackbite launch".to_string()),
            notes: Vec::new(),
            glossary: vec![
                entry("RTT", &[]),
                entry("Stackbite", &["stack byte"]),
                entry("Roadmap", &[]),
            ],
            background: vec!["[Roadmap] Stackbite ships on Friday after QA sign-off.".to_string()],
        })
    );

    let _ = fs::remove_dir_all(&data_dir);
}

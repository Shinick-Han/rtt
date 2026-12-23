//! End-to-end `rtt-runtime` assembly tests for Say compose translation (`say-plan` 3.3, 6).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtt_core::{
    CancelToken, CaptionSource, ComposeId, ComposeRequest, ComposeState, Config, Lang, LlmError,
    NotesExport, NotesSettings, SharedNotesSettings, Timestamp, TranslateOutput, TranslateRequest,
    Translator, UiCommand, Usage,
};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::SharedEngineGate;
use rtt_session_core::EngineGate;
use rtt_store::{load_recent_history, load_usage, UtcOffset};
use rtt_testkit::{FakeReplySuggester, ManualClock, RecordingUiSink, ReplayMode, ReplaySource};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_runtime_compose_{tag}_{}_{}",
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

/// Translator whose first two `compose` calls synchronize on a 2-party [`Barrier`],
/// proving `ThreadSpawner` runs two compose workers concurrently.
struct BarrierComposeTranslator {
    barrier: Barrier,
    calls: Mutex<Vec<ComposeRequest>>,
}

impl BarrierComposeTranslator {
    fn new() -> Self {
        Self {
            barrier: Barrier::new(2),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<ComposeRequest> {
        self.calls.lock().unwrap().clone()
    }
}

impl Translator for BarrierComposeTranslator {
    fn translate(
        &self,
        _req: &TranslateRequest,
        _cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        unreachable!("no captions sent in this test")
    }

    fn compose(
        &self,
        req: &ComposeRequest,
        _cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let idx = {
            let mut guard = self.calls.lock().unwrap();
            guard.push(req.clone());
            guard.len()
        };
        if idx <= 2 {
            // Only unblocks when two compose workers are running concurrently.
            self.barrier.wait();
        }
        Ok(TranslateOutput {
            text: format!("spoken:{idx}:{}", req.text),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 1_000,
                cached_input_tokens: 0,
                output_tokens: 200,
            },
            latency_ms: 5,
        })
    }
}

#[test]
fn assembled_runtime_say_compose_runs_two_concurrently_persists_usage_and_excludes_history_and_notes(
) {
    let data_dir = unique_temp_dir("concurrent");
    let kst = UtcOffset::from_hms(9, 0, 0).expect("KST");
    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock = Arc::new(ManualClock::new(base_ts));
    let translator = Arc::new(BarrierComposeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        history_enabled: true,
        notes_enabled: true,
        ..Config::default()
    };
    let notes_settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });

    let gate = Arc::new(SharedEngineGate::default());
    gate.set_captions(false);
    gate.set_target_language(Lang::Ko);

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: cfg,
            startup_notices: Vec::new(),
            translator: translator.clone(),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings,
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock,
            utc_offset: kst,
            session_id: Some("say-runtime-1".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(|| {
            Box::new(ReplaySource::new(Vec::new(), ReplayMode::Immediate)) as Box<dyn CaptionSource>
        }),
        ui.clone(),
        gate,
    )
    .expect("start assembled runtime");

    // Submit 3 compose commands: 1 & 2 must run concurrently to pass the barrier, then 3 runs.
    cmd_sink(UiCommand::Compose {
        id: ComposeId(1),
        text: "첫 번째".to_string(),
    });
    cmd_sink(UiCommand::Compose {
        id: ComposeId(2),
        text: "두 번째".to_string(),
    });
    cmd_sink(UiCommand::Compose {
        id: ComposeId(3),
        text: "세 번째".to_string(),
    });

    assert!(
        wait_until(Duration::from_secs(3), || {
            ui.compose_updates()
                .iter()
                .filter(|(_, state)| matches!(state, ComposeState::Done { .. }))
                .count()
                == 3
        }),
        "all 3 compose requests should complete (first 2 concurrently)"
    );

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let _report = runtime.shutdown();

    assert_eq!(translator.calls().len(), 3);

    // Usage persisted to usage.json.
    let usage = load_usage(&data_dir);
    let total_usd: f64 = usage.days.values().sum();
    assert!(total_usd > 0.0);

    // History and notes contain zero Say data.
    let history = load_recent_history(&data_dir, 50);
    assert!(history.entries.is_empty());
    let notes_dir = data_dir.join("notes");
    if notes_dir.exists() {
        let files: Vec<_> = fs::read_dir(&notes_dir)
            .expect("read notes dir")
            .filter_map(Result::ok)
            .collect();
        assert!(
            files.is_empty(),
            "Say must not create note files: {files:?}"
        );
    }

    let _ = fs::remove_dir_all(&data_dir);
}

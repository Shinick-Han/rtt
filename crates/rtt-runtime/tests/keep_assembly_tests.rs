//! Headless assembly integration tests for `LoadOlderHistory`, `PreviousNote`, and
//! `SaveLive` with injected temporary `data_dir` and `saved_dir` (`docs/keep-plan.md` 7).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtt_core::{
    CaptionSource, Config, FixedAvailability, Keynote, NoteId, NotesExport, NullNoteTaker,
    SaveOutcome, SaveRange, SentenceId, SharedNotesSettings, Speaker, Timestamp, UiCommand,
};
use rtt_notes::{save_note, NoteRecord};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::{resolve_saved_dir_override_from, SharedEngineGate};
use rtt_store::{parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplaySource,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-runtime-keep-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> Timestamp {
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.000+09:00");
    parse_rfc3339_timestamp(&raw).expect("valid RFC 3339 timestamp")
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

#[test]
fn resolve_saved_dir_override_handles_missing_blank_and_set() {
    assert_eq!(resolve_saved_dir_override_from(None), None);
    assert_eq!(resolve_saved_dir_override_from(Some("   ")), None);
    assert_eq!(
        resolve_saved_dir_override_from(Some("  C:\\temp\\saved  ")),
        Some(PathBuf::from("C:\\temp\\saved"))
    );
}

#[test]
fn assembled_runtime_emits_previous_note_loads_older_history_and_saves_to_injected_dir() {
    let data_dir = TempDir::new("data");
    let saved_root = TempDir::new("saved");
    let saved_dir = saved_root.path().join("Saved");

    let store = DataStore::with_offset(data_dir.path(), "prior-run", kst());
    let t1 = ts_kst(2026, 11, 28, 18, 10, 0);
    let t2 = ts_kst(2026, 11, 29, 14, 36, 5);
    let t3 = ts_kst(2026, 11, 29, 14, 36, 12);
    store
        .append_history(SentenceId(1), t1, "Yesterday caption.", "어제 자막.", "m")
        .unwrap();
    store
        .append_history(
            SentenceId(2),
            t2,
            "That's a great point about the build.",
            "빌드에 대해 좋은 지적이에요.",
            "m",
        )
        .unwrap();
    store
        .append_history_with_speaker(
            SentenceId(3),
            t3,
            "나는 내일 다시 해 볼게.",
            "",
            "m",
            Some(Speaker::Me),
        )
        .unwrap();

    // Seed a prior note from 30 minutes ago.
    let mut prior_note = NoteRecord::new(
        NoteId("20261129-143000".to_string()),
        "RTT 2026-11-29 14:30".to_string(),
        ts_kst(2026, 11, 29, 14, 30, 0),
        NotesExport::Off,
    );
    prior_note.push_keynotes(vec![Keynote {
        at: ts_kst(2026, 11, 29, 14, 35, 0),
        text: "Build pipeline reviewed".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    prior_note.ended = true;
    save_note(data_dir.path(), &prior_note, kst()).unwrap();

    let now = ts_kst(2026, 11, 29, 15, 0, 0);
    let ui = Arc::new(RecordingUiSink::new());
    let cfg = Config {
        notes_enabled: true,
        ..Config::default()
    };
    let notes_settings = SharedNotesSettings::new(cfg.notes_settings());

    let (runtime, cmd_sink) = AssembledRuntime::start_gated_with_saved_dir(
        AssemblyConfig {
            data_dir: data_dir.path().to_path_buf(),
            config: cfg,
            startup_notices: Vec::new(),
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(NullNoteTaker),
            notes_settings,
            llm_available: Arc::new(FixedAvailability(true)),
            clock: Arc::new(ManualClock::new(now)),
            utc_offset: kst(),
            session_id: Some("keep-test-run".to_string()),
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
        Arc::clone(&ui) as Arc<dyn rtt_core::UiSink>,
        Arc::new(SharedEngineGate::default()),
        saved_dir.clone(),
    )
    .expect("start_gated_with_saved_dir");

    // 1. PreviousNote arrives on startup.
    assert!(wait_until(Duration::from_secs(3), || {
        !ui.previous_notes().is_empty()
    }));
    let prev = ui.previous_notes();
    assert_eq!(prev.len(), 1);
    assert_eq!(prev[0].id, Some(prior_note.id));
    assert_eq!(prev[0].keynotes[0].text, "Build pipeline reviewed");

    // 2. LoadOlderHistory spans across days off the pipeline thread.
    cmd_sink(UiCommand::LoadOlderHistory {
        before: t3,
        limit: 10,
    });
    assert!(wait_until(Duration::from_secs(3), || {
        !ui.history_older_updates().is_empty()
    }));
    let older = ui.history_older_updates();
    assert_eq!(older.len(), 1);
    assert!(older[0].1, "reached_start must be true");
    let older_sources: Vec<&str> = older[0].0.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(
        older_sources,
        vec![
            "Yesterday caption.",
            "That's a great point about the build.",
        ]
    );

    // 3. SaveLive writes Today's entries into the injected temporary saved_dir.
    cmd_sink(UiCommand::SaveLive {
        range: SaveRange::Today,
    });
    assert!(wait_until(Duration::from_secs(3), || {
        !ui.save_results().is_empty()
    }));
    let saved = ui.save_results();
    assert_eq!(saved.len(), 1);
    let written_path = match &saved[0] {
        SaveOutcome::Saved { path, lines } => {
            assert_eq!(*lines, 2);
            PathBuf::from(path)
        }
        other => panic!("expected Saved, got {other:?}"),
    };
    assert!(written_path.starts_with(&saved_dir));
    let content = fs::read_to_string(&written_path).expect("read written md");
    assert_eq!(
        content,
        concat!(
            "# Live 2026-11-29 14:36\u{2013}14:36\n",
            "\n",
            "- **14:36:05** That's a great point about the build.\n",
            "  빌드에 대해 좋은 지적이에요.\n",
            "- **14:36:12** (Me) 나는 내일 다시 해 볼게.\n",
        )
    );

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
}

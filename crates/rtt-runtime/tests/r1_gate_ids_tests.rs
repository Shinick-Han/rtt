//! Revision R1 tests for `AssembledRuntime::start_gated`:
//! - R1-2: SentenceId monotonic offsetting across caption-gate restarts.
//! - Open-sentence flush/close when the caption gate turns off so entries never stay stuck
//!   in `EntryState::Open` or `EntryState::Translating`.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Config, EntryState, LogEntry, Phase, SentenceId,
    SentenceUpdate, SourceStatus, StopToken, Timestamp,
};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::SharedEngineGate;
use rtt_session_core::EngineGate;
use rtt_store::{load_recent_history, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static R1_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = R1_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("rtt_runtime_r1_{tag}_{}_{seq}", std::process::id()));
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

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn final_entries_by_id(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for entry in ui.entries() {
        map.insert(entry.id, entry);
    }
    map
}

struct ScriptedGatedSource {
    events: Vec<(u64, String, Phase)>,
    started: Arc<AtomicUsize>,
    exited: Arc<AtomicUsize>,
}

impl CaptionSource for ScriptedGatedSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        self.started.fetch_add(1, Ordering::SeqCst);
        sink(CaptionEvent::Status(SourceStatus::Starting));
        sink(CaptionEvent::Status(SourceStatus::Ready));

        for (idx, (raw_id, text, phase)) in self.events.into_iter().enumerate() {
            sink(CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(raw_id),
                text,
                phase,
                at: Timestamp::from_millis(1_795_650_000_000 + (idx as i64) * 100),
            }));
        }

        while !stop.is_stopped() {
            thread::sleep(Duration::from_millis(10));
        }
        self.exited.fetch_add(1, Ordering::SeqCst);
    }
}

fn make_cfg(
    data_dir: PathBuf,
    partial_translation: bool,
    translator: Arc<FakeTranslator>,
) -> AssemblyConfig {
    AssemblyConfig {
        data_dir,
        config: Config {
            partial_translation,
            partial_min_chars: 10,
            partial_interval_ms: 100,
            ..Default::default()
        },
        startup_notices: Vec::new(),
        translator,
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        notes_settings: rtt_core::SharedNotesSettings::new(
            rtt_core::Config::default().notes_settings(),
        ),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        clock: Arc::new(ManualClock::from_millis(1_795_650_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("r1-test".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    }
}

#[test]
fn r1_2_gated_source_restarts_offset_sentence_ids_monotonically() {
    let dir = TempDir::new("id_offset");
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(true, true));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));

    // Run 1: raw IDs 1..=3 (with Open -> Closed on #1 to confirm stable mapping within a run)
    // Run 2: raw IDs 1..=2 -> must arrive in engine as 4..=5
    // Run 3: emits 0 sentences -> offset must remain 5
    // Run 4: raw ID 1 -> must arrive in engine as 6
    let scripts = Arc::new(Mutex::new(VecDeque::from([
        vec![
            (1, "Run1 line1 open".to_string(), Phase::Open),
            (1, "Run1 line1.".to_string(), Phase::Closed),
            (2, "Run1 line2.".to_string(), Phase::Closed),
            (3, "Run1 line3.".to_string(), Phase::Closed),
        ],
        vec![
            (1, "Run2 line1.".to_string(), Phase::Closed),
            (2, "Run2 line2.".to_string(), Phase::Closed),
        ],
        vec![],
        vec![(1, "Run4 line1.".to_string(), Phase::Closed)],
    ])));

    let scripts_ref = Arc::clone(&scripts);
    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        let events = scripts_ref
            .lock()
            .expect("lock scripts")
            .pop_front()
            .unwrap_or_default();
        Box::new(ScriptedGatedSource {
            events,
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
        })
    });

    let cfg = make_cfg(dir.path(), false, Arc::clone(&translator));
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui.clone(), Arc::clone(&gate))
            .expect("start_gated");

    // Wait for Run 1 sentences 1..=3 to finish translating.
    assert!(wait_until(Duration::from_secs(2), || {
        let map = final_entries_by_id(&ui);
        (1..=3).all(|id| {
            map.get(&SentenceId(id))
                .is_some_and(|e| e.state == EntryState::Done)
        })
    }));

    // Cycle OFF -> ON for Run 2 (raw IDs 1..=2 -> engine IDs 4..=5).
    gate.set_captions(false);
    assert!(wait_until(Duration::from_secs(1), || {
        exited.load(Ordering::SeqCst) == 1
    }));
    gate.set_captions(true);
    assert!(wait_until(Duration::from_secs(2), || {
        let map = final_entries_by_id(&ui);
        (4..=5).all(|id| {
            map.get(&SentenceId(id))
                .is_some_and(|e| e.state == EntryState::Done)
        })
    }));

    // Cycle OFF -> ON for Run 3 (empty run), then OFF -> ON for Run 4 (raw ID 1 -> engine ID 6).
    gate.set_captions(false);
    assert!(wait_until(Duration::from_secs(1), || {
        exited.load(Ordering::SeqCst) == 2
    }));
    gate.set_captions(true);
    assert!(wait_until(Duration::from_secs(1), || {
        started.load(Ordering::SeqCst) == 3
    }));
    gate.set_captions(false);
    assert!(wait_until(Duration::from_secs(1), || {
        exited.load(Ordering::SeqCst) == 3
    }));
    gate.set_captions(true);
    assert!(wait_until(Duration::from_secs(2), || {
        final_entries_by_id(&ui)
            .get(&SentenceId(6))
            .is_some_and(|e| e.state == EntryState::Done)
    }));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    // Verify all 6 distinct sentence IDs arrived with their exact texts without overwriting 1..=3.
    let final_map = final_entries_by_id(&ui);
    let ids: Vec<u64> = final_map.keys().map(|id| id.0).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(final_map[&SentenceId(1)].source, "Run1 line1.");
    assert_eq!(final_map[&SentenceId(2)].source, "Run1 line2.");
    assert_eq!(final_map[&SentenceId(3)].source, "Run1 line3.");
    assert_eq!(final_map[&SentenceId(4)].source, "Run2 line1.");
    assert_eq!(final_map[&SentenceId(5)].source, "Run2 line2.");
    assert_eq!(final_map[&SentenceId(6)].source, "Run4 line1.");

    let req_ids: Vec<u64> = translator.requests().into_iter().map(|r| r.id.0).collect();
    assert_eq!(req_ids, vec![1, 2, 3, 4, 5, 6]);
}

#[test]
fn r1_2_open_sentence_closes_and_completes_when_captions_turn_off_with_translation_on() {
    let dir = TempDir::new("close_open_on");
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("중간 번역");
    translator.push_ok("닫힌 최종 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(true, true));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));

    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        Box::new(ScriptedGatedSource {
            events: vec![(
                1,
                "This sentence stays open until captions turn off".to_string(),
                Phase::Open,
            )],
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
        })
    });

    // Enable partial translation to verify the open entry does not get stuck in Translating/Open.
    let cfg = make_cfg(dir.path(), true, Arc::clone(&translator));
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui.clone(), Arc::clone(&gate))
            .expect("start_gated");

    // Wait for the Open sentence (and its partial translation) to reach the pipeline.
    assert!(wait_until(Duration::from_secs(2), || {
        translator.call_count() >= 1 && final_entries_by_id(&ui).contains_key(&SentenceId(1))
    }));
    // History must still be empty because the sentence is only Open so far.
    assert!(load_recent_history(&dir.path(), 10).entries.is_empty());

    // Turn captions OFF while translation remains ON (e.g., playback following mode).
    gate.set_captions(false);
    assert!(wait_until(Duration::from_secs(2), || {
        exited.load(Ordering::SeqCst) == 1
            && final_entries_by_id(&ui)
                .get(&SentenceId(1))
                .is_some_and(|e| {
                    e.state == EntryState::Done
                        && e.translation.as_deref() == Some("닫힌 최종 번역")
                })
    }));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    // Final UI state is Done (not Open or Translating) and persisted to history.
    let final_entry = final_entries_by_id(&ui)
        .remove(&SentenceId(1))
        .expect("sentence 1");
    assert_eq!(final_entry.state, EntryState::Done);
    assert_eq!(final_entry.translation.as_deref(), Some("닫힌 최종 번역"));

    let history = load_recent_history(&dir.path(), 10);
    assert_eq!(history.entries.len(), 1);
    assert_eq!(
        history.entries[0].source,
        "This sentence stays open until captions turn off"
    );
    assert_eq!(
        history.entries[0].translation.as_deref(),
        Some("닫힌 최종 번역")
    );
}

#[test]
fn r1_2_open_sentence_closes_as_done_none_when_captions_and_translation_both_turn_off() {
    let dir = TempDir::new("close_open_off");
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(true, true));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));

    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        Box::new(ScriptedGatedSource {
            events: vec![(1, "Short open".to_string(), Phase::Open)],
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
        })
    });

    let cfg = make_cfg(dir.path(), false, Arc::clone(&translator));
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui.clone(), Arc::clone(&gate))
            .expect("start_gated");

    assert!(wait_until(Duration::from_secs(2), || {
        final_entries_by_id(&ui)
            .get(&SentenceId(1))
            .is_some_and(|e| e.state == EntryState::Open)
    }));

    // Switch to RecordOnly: both translation and captions turn off.
    gate.set_translation(false);
    gate.set_captions(false);
    assert!(wait_until(Duration::from_secs(2), || {
        exited.load(Ordering::SeqCst) == 1
            && final_entries_by_id(&ui)
                .get(&SentenceId(1))
                .is_some_and(|e| e.state == EntryState::Done)
    }));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    assert_eq!(translator.call_count(), 0);
    let final_entry = final_entries_by_id(&ui)
        .remove(&SentenceId(1))
        .expect("sentence 1");
    assert_eq!(final_entry.state, EntryState::Done);
    assert_eq!(final_entry.translation, None);

    let history = load_recent_history(&dir.path(), 10);
    assert_eq!(history.entries.len(), 1);
    assert_eq!(history.entries[0].source, "Short open");
    assert_eq!(history.entries[0].translation, None);
}

//! Integration tests for `SharedEngineGate` and `AssembledRuntime::start_gated` (G-3 through G-6).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, EntryState, Phase, SentenceId,
    SentenceUpdate, SourceStatus, StopToken, Timestamp, UiUpdate,
};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::SharedEngineGate;
use rtt_session_core::EngineGate;
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static GATE_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = GATE_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt_runtime_gate_{tag}_{}_{seq}",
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

struct FakeGatedSource {
    instance_id: usize,
    started: Arc<AtomicUsize>,
    exited: Arc<AtomicUsize>,
    emit_sentence: Option<(u64, String)>,
    emit_error_on_stop: bool,
    exit_delay: Duration,
    order_log: Option<Arc<Mutex<Vec<&'static str>>>>,
}

impl CaptionSource for FakeGatedSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        self.started.fetch_add(1, Ordering::SeqCst);
        sink(CaptionEvent::Status(SourceStatus::Starting));
        sink(CaptionEvent::Status(SourceStatus::Ready));

        if let Some((id, text)) = self.emit_sentence {
            sink(CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(id),
                text,
                phase: Phase::Closed,
                at: Timestamp::from_millis(1_795_600_000_000 + (self.instance_id as i64) * 1_000),
            }));
        }

        while !stop.is_stopped() {
            thread::sleep(Duration::from_millis(10));
        }

        if self.emit_error_on_stop {
            sink(CaptionEvent::Status(SourceStatus::Lost {
                reason: "simulated teardown lost".to_string(),
            }));
            sink(CaptionEvent::Status(SourceStatus::Unavailable {
                reason: "simulated teardown unavailable".to_string(),
            }));
        }

        if !self.exit_delay.is_zero() {
            thread::sleep(self.exit_delay);
        }

        if let Some(ref log) = self.order_log {
            log.lock().expect("lock order log").push("captions_exited");
        }
        self.exited.fetch_add(1, Ordering::SeqCst);
    }
}

struct DropRecordingClock {
    inner: ManualClock,
    order_log: Arc<Mutex<Vec<&'static str>>>,
}

impl Clock for DropRecordingClock {
    fn now(&self) -> Timestamp {
        self.inner.now()
    }
}

impl Drop for DropRecordingClock {
    fn drop(&mut self) {
        self.order_log
            .lock()
            .expect("lock order log")
            .push("pipeline_exited");
    }
}

fn base_assembly_cfg(
    data_dir: PathBuf,
    translator: Arc<FakeTranslator>,
    clock: Arc<dyn Clock>,
) -> AssemblyConfig {
    AssemblyConfig {
        data_dir,
        config: Config {
            partial_translation: false,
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
        clock,
        utc_offset: UtcOffset::UTC,
        session_id: Some("gate-test".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    }
}

#[test]
fn g3_g4_start_gated_with_captions_off_never_calls_factory() {
    let dir = TempDir::new("off_start");
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(false, false));

    let calls_ref = Arc::clone(&factory_calls);
    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        let id = calls_ref.fetch_add(1, Ordering::SeqCst) + 1;
        Box::new(FakeGatedSource {
            instance_id: id,
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
            emit_sentence: None,
            emit_error_on_stop: false,
            exit_delay: Duration::ZERO,
            order_log: None,
        })
    });

    let cfg = base_assembly_cfg(
        dir.path(),
        Arc::new(FakeTranslator::new()),
        Arc::new(ManualClock::from_millis(1_795_600_000_000)),
    );
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui.clone(), Arc::clone(&gate))
            .expect("start_gated");

    thread::sleep(Duration::from_millis(250));
    assert_eq!(factory_calls.load(Ordering::SeqCst), 0);
    assert_eq!(started.load(Ordering::SeqCst), 0);
    assert!(
        !ui.updates()
            .iter()
            .any(|u| matches!(u, UiUpdate::Source(_))),
        "no SourceStatus should be emitted while captions gate is off"
    );

    let stop_start = Instant::now();
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(
        stop_start.elapsed() < Duration::from_millis(500),
        "shutdown took {:?}",
        stop_start.elapsed()
    );
    assert_eq!(factory_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn g3_g4_g5_toggle_captions_recreates_source_stops_within_500ms_and_suppresses_errors() {
    let dir = TempDir::new("toggle_cycle");
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫 번째 번역.");
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(false, true));

    let calls_ref = Arc::clone(&factory_calls);
    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        let id = calls_ref.fetch_add(1, Ordering::SeqCst) + 1;
        Box::new(FakeGatedSource {
            instance_id: id,
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
            // Real caption sources restart raw IDs at 1 on each run; R1-2 offsets run 2 to SentenceId(2).
            emit_sentence: Some((1, format!("Sentence from run {id}."))),
            emit_error_on_stop: true,
            exit_delay: Duration::ZERO,
            order_log: None,
        })
    });

    let cfg = base_assembly_cfg(
        dir.path(),
        Arc::clone(&translator),
        Arc::new(ManualClock::from_millis(1_795_600_000_000)),
    );
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui.clone(), Arc::clone(&gate))
            .expect("start_gated");

    // Initially off -> 0 factory calls.
    assert_eq!(factory_calls.load(Ordering::SeqCst), 0);

    // 1. Turn captions ON -> factory called once, sentence #1 translated.
    gate.set_captions(true);
    assert!(
        wait_until(Duration::from_secs(2), || {
            factory_calls.load(Ordering::SeqCst) == 1
                && ui
                    .entries()
                    .iter()
                    .any(|e| e.id == SentenceId(1) && e.state == EntryState::Done)
        }),
        "expected first caption source to start and translate sentence #1"
    );
    assert_eq!(translator.call_count(), 1);

    // 2. Turn captions OFF -> source run exits within 500ms, and teardown Lost/Unavailable are suppressed (G-5).
    let off_requested = Instant::now();
    gate.set_captions(false);
    assert!(
        wait_until(Duration::from_millis(500), || {
            exited.load(Ordering::SeqCst) == 1
        }),
        "expected caption source to exit within 500ms of set_captions(false), elapsed={:?}",
        off_requested.elapsed()
    );
    assert!(
        off_requested.elapsed() < Duration::from_millis(500),
        "expected stop < 500ms, got {:?}",
        off_requested.elapsed()
    );

    let has_error_status = ui.updates().iter().any(|u| {
        matches!(
            u,
            UiUpdate::Source(SourceStatus::Lost { .. } | SourceStatus::Unavailable { .. })
        )
    });
    assert!(
        !has_error_status,
        "G-5 violated: Lost/Unavailable emitted when gate turned off captions"
    );

    // 3. Disable translation via gate, then turn captions ON again -> factory called a 2nd time,
    //    sentence #2 completes as Done with translation=None and 0 new translator calls!
    gate.set_translation(false);
    gate.set_captions(true);
    assert!(
        wait_until(Duration::from_secs(2), || {
            factory_calls.load(Ordering::SeqCst) == 2
                && ui
                    .entries()
                    .iter()
                    .any(|e| e.id == SentenceId(2) && e.state == EntryState::Done)
        }),
        "expected second caption source run to emit sentence #2"
    );
    assert_eq!(translator.call_count(), 1);
    let s2 = ui
        .entries()
        .into_iter()
        .rev()
        .find(|e| e.id == SentenceId(2))
        .expect("sentence #2 entry");
    assert_eq!(s2.state, EntryState::Done);
    assert_eq!(s2.translation, None);

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert_eq!(exited.load(Ordering::SeqCst), 2);
}

#[test]
fn g6_rapid_transitions_within_200ms_apply_only_final_value() {
    let dir = TempDir::new("debounce");
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(false, false));

    let calls_ref = Arc::clone(&factory_calls);
    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        let id = calls_ref.fetch_add(1, Ordering::SeqCst) + 1;
        Box::new(FakeGatedSource {
            instance_id: id,
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
            emit_sentence: None,
            emit_error_on_stop: false,
            exit_delay: Duration::ZERO,
            order_log: None,
        })
    });

    let cfg = base_assembly_cfg(
        dir.path(),
        Arc::new(FakeTranslator::new()),
        Arc::new(ManualClock::from_millis(1_795_600_000_000)),
    );
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui, Arc::clone(&gate))
            .expect("start_gated");

    // Case A: off -> on -> off -> on -> off within 200ms => final value is off => 0 factory calls.
    gate.set_captions(true);
    thread::sleep(Duration::from_millis(30));
    gate.set_captions(false);
    thread::sleep(Duration::from_millis(30));
    gate.set_captions(true);
    thread::sleep(Duration::from_millis(30));
    gate.set_captions(false);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        factory_calls.load(Ordering::SeqCst),
        0,
        "G-6: rapid off->on->off burst must not invoke factory"
    );

    // Case B: off -> on -> off -> on within 200ms => final value is on => exactly 1 factory call.
    gate.set_captions(true);
    thread::sleep(Duration::from_millis(30));
    gate.set_captions(false);
    thread::sleep(Duration::from_millis(30));
    gate.set_captions(true);
    assert!(wait_until(Duration::from_secs(2), || {
        started.load(Ordering::SeqCst) == 1
    }));
    thread::sleep(Duration::from_millis(250));
    assert_eq!(
        factory_calls.load(Ordering::SeqCst),
        1,
        "G-6: rapid off->on->off->on burst must invoke factory only once"
    );

    // Case C: while running, on -> off -> on within 200ms => running source is NOT stopped or recreated.
    gate.set_captions(false);
    thread::sleep(Duration::from_millis(40));
    gate.set_captions(true);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        exited.load(Ordering::SeqCst),
        0,
        "G-6: rapid on->off->on must keep active source running"
    );
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert_eq!(exited.load(Ordering::SeqCst), 1);
}

#[test]
fn g3_g4_shutdown_joins_captions_before_pipeline() {
    let dir = TempDir::new("shutdown_order");
    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let started = Arc::new(AtomicUsize::new(0));
    let exited = Arc::new(AtomicUsize::new(0));
    let ui = Arc::new(RecordingUiSink::new());
    let gate = Arc::new(SharedEngineGate::new(true, true));

    let started_ref = Arc::clone(&started);
    let exited_ref = Arc::clone(&exited);
    let order_ref = Arc::clone(&order);
    let make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send> = Box::new(move || {
        Box::new(FakeGatedSource {
            instance_id: 1,
            started: Arc::clone(&started_ref),
            exited: Arc::clone(&exited_ref),
            emit_sentence: None,
            emit_error_on_stop: false,
            exit_delay: Duration::from_millis(30),
            order_log: Some(Arc::clone(&order_ref)),
        })
    });

    let clock = Arc::new(DropRecordingClock {
        inner: ManualClock::from_millis(1_795_600_000_000),
        order_log: Arc::clone(&order),
    });
    let cfg = base_assembly_cfg(dir.path(), Arc::new(FakeTranslator::new()), clock);
    let (runtime, _cmd_sink) =
        AssembledRuntime::start_gated(cfg, make_source, ui, gate).expect("start_gated");

    // Started with captions=true -> source launches immediately without 200ms debounce.
    assert!(wait_until(Duration::from_millis(300), || {
        started.load(Ordering::SeqCst) == 1
    }));

    let stop_started = Instant::now();
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(
        stop_started.elapsed() < Duration::from_millis(500),
        "shutdown took {:?}",
        stop_started.elapsed()
    );

    let recorded = order.lock().expect("lock order log").clone();
    assert_eq!(
        recorded,
        vec!["captions_exited", "pipeline_exited"],
        "shutdown must finish captions before shutting down pipeline"
    );
}

//! Integration tests for RT-1, RT-2, and RT-3 wiring between `SharedEngineGate`,
//! `AssembledRuntime::start_gated`, `ActivityMeter`, and `rtt-pipeline`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Config, EntryState, Phase, SentenceId,
    SentenceUpdate, SourceStatus, Speaker, SpeakerEmbedder, SpeakerProfile, SpeakerProfileStore,
    StopToken, Timestamp, UiCommand, UiUpdate,
};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::SharedEngineGate;
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, AudioErrorKind, CaptureSource, EngineGate,
    MicCaptionsState, SpeakerParams,
};
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static RT_SPEAKER_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = RT_SPEAKER_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt_runtime_speaker_{tag}_{}_{seq}",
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

struct StubMeter {
    running: AtomicBool,
    starts: AtomicUsize,
    stops: AtomicUsize,
    sys_act: Mutex<Activity>,
    mic_act: Mutex<Activity>,
    failure: Mutex<Option<AudioError>>,
}

impl StubMeter {
    fn new(sys: Activity, mic: Activity) -> Self {
        Self {
            running: AtomicBool::new(false),
            starts: AtomicUsize::new(0),
            stops: AtomicUsize::new(0),
            sys_act: Mutex::new(sys),
            mic_act: Mutex::new(mic),
            failure: Mutex::new(None),
        }
    }
}

impl ActivityMeter for StubMeter {
    fn start(&self) -> Result<(), AudioError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
    }

    fn is_running(&self, _source: CaptureSource) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn activity(&self, source: CaptureSource, _from: Timestamp, _to: Timestamp) -> Activity {
        match source {
            CaptureSource::SystemOutput => *self.sys_act.lock().expect("lock"),
            CaptureSource::Microphone => *self.mic_act.lock().expect("lock"),
        }
    }

    fn take_failure(&self) -> Option<AudioError> {
        self.failure.lock().expect("lock").take()
    }
}

struct EmittingSource {
    sentence: (u64, String),
}

impl CaptionSource for EmittingSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        sink(CaptionEvent::Status(SourceStatus::Starting));
        sink(CaptionEvent::Status(SourceStatus::Ready));
        sink(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(self.sentence.0),
            text: self.sentence.1,
            phase: Phase::Closed,
            at: Timestamp::from_millis(1_795_700_005_000),
        }));
        while !stop.is_stopped() {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn rt1_rt2_start_gated_wires_speaker_attribution_and_skips_me_translation() {
    let dir = TempDir::new("rt1_rt2");
    let meter = Arc::new(StubMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    ));
    let gate = Arc::new(
        SharedEngineGate::new(true, true).with_speaker(meter.clone(), SpeakerParams::default()),
    );
    gate.set_mic_captions(true);
    // Simulate caption source reporting MicCaptionsState::On.
    gate.mic_switch().set_state(MicCaptionsState::On);

    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = AssemblyConfig {
        data_dir: dir.path(),
        config: Config {
            partial_translation: false,
            ..Default::default()
        },
        startup_notices: Vec::new(),
        translator: translator.clone(),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        notes_settings: rtt_core::SharedNotesSettings::new(
            rtt_core::Config::default().notes_settings(),
        ),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        clock: Arc::new(ManualClock::from_millis(1_795_700_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("rt2-me".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    };

    let (runtime, _cmd_sink) = AssembledRuntime::start_gated(
        cfg,
        Box::new(|| {
            Box::new(EmittingSource {
                sentence: (1, "My own microphone sentence.".to_string()),
            })
        }),
        ui.clone(),
        Arc::clone(&gate),
    )
    .expect("start_gated");

    assert!(wait_until(Duration::from_secs(2), || {
        ui.entries()
            .iter()
            .any(|e| e.id == SentenceId(1) && e.state == EntryState::Done)
    }));

    assert_eq!(translator.call_count(), 0);
    let entry = ui
        .entries()
        .into_iter()
        .rev()
        .find(|e| e.id == SentenceId(1))
        .expect("entry 1");
    assert_eq!(entry.speaker, Some(Speaker::Me));
    assert_eq!(entry.translation, None);

    // Inject async meter failure and verify RT-3 Notice arrives on pipeline tick.
    *meter.failure.lock().expect("lock") = Some(AudioError::new(
        AudioErrorKind::Backend,
        "device disconnected",
    ));
    assert!(wait_until(Duration::from_secs(2), || {
        ui.notices()
            .iter()
            .any(|n| n.contains("Speaker detection stopped: device disconnected"))
    }));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert_eq!(meter.stops.load(Ordering::SeqCst), 1);
}

#[test]
fn rt2_without_speaker_meter_leaves_attribution_off_and_translates_normally() {
    let dir = TempDir::new("rt2_no_meter");
    let gate = Arc::new(SharedEngineGate::new(true, true));
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("정상 번역.");
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = AssemblyConfig {
        data_dir: dir.path(),
        config: Config {
            partial_translation: false,
            ..Default::default()
        },
        startup_notices: Vec::new(),
        translator: translator.clone(),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        notes_settings: rtt_core::SharedNotesSettings::new(
            rtt_core::Config::default().notes_settings(),
        ),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        clock: Arc::new(ManualClock::from_millis(1_795_700_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("rt2-nometer".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    };

    let (runtime, _cmd_sink) = AssembledRuntime::start_gated(
        cfg,
        Box::new(|| {
            Box::new(EmittingSource {
                sentence: (1, "Regular sentence.".to_string()),
            })
        }),
        ui.clone(),
        gate,
    )
    .expect("start_gated");

    assert!(wait_until(Duration::from_secs(2), || {
        ui.entries()
            .iter()
            .any(|e| e.id == SentenceId(1) && e.state == EntryState::Done)
    }));

    assert_eq!(translator.call_count(), 1);
    let entry = ui
        .entries()
        .into_iter()
        .rev()
        .find(|e| e.id == SentenceId(1))
        .expect("entry 1");
    assert_eq!(entry.speaker, None);
    assert_eq!(entry.translation.as_deref(), Some("정상 번역."));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
}

#[test]
fn rt1_g6_debounce_preserves_caption_source_and_reconciles_meter() {
    let dir = TempDir::new("rt1_g6_debounce");
    let meter = Arc::new(StubMeter::new(
        Activity {
            voiced_ms: 800,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    ));
    let gate = Arc::new(
        SharedEngineGate::new(true, true).with_speaker(meter.clone(), SpeakerParams::default()),
    );
    gate.set_mic_captions(true);
    gate.mic_switch().set_state(MicCaptionsState::On);

    let starts = Arc::new(AtomicUsize::new(0));
    let starts_factory = Arc::clone(&starts);

    struct CountingIdleSource {
        starts: Arc<AtomicUsize>,
    }
    impl CaptionSource for CountingIdleSource {
        fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
            self.starts.fetch_add(1, Ordering::SeqCst);
            sink(CaptionEvent::Status(SourceStatus::Starting));
            sink(CaptionEvent::Status(SourceStatus::Ready));
            while !stop.is_stopped() {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    let ui = Arc::new(RecordingUiSink::new());
    let cfg = AssemblyConfig {
        data_dir: dir.path(),
        config: Config::default(),
        startup_notices: Vec::new(),
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        notes_settings: rtt_core::SharedNotesSettings::new(
            rtt_core::Config::default().notes_settings(),
        ),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        clock: Arc::new(ManualClock::from_millis(1_795_700_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("rt1-debounce".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    };

    let (runtime, _cmd_sink) = AssembledRuntime::start_gated(
        cfg,
        Box::new(move || {
            Box::new(CountingIdleSource {
                starts: Arc::clone(&starts_factory),
            })
        }),
        ui,
        Arc::clone(&gate),
    )
    .expect("start_gated");

    assert!(wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    }));

    // Rapid off -> on within 200ms G-6 debounce window must NOT restart caption source.
    gate.set_captions(false);
    assert_eq!(gate.mic_captions_state(), MicCaptionsState::Off);
    thread::sleep(Duration::from_millis(50));
    gate.set_captions(true);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        starts.load(Ordering::SeqCst),
        1,
        "G-6 debounce should prevent source restart on brief toggle"
    );
    assert!(meter.running.load(Ordering::SeqCst));

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(!meter.running.load(Ordering::SeqCst));
}

#[test]
fn lf_t6_shared_engine_gate_and_runtime_wire_live_translate_me() {
    use std::sync::mpsc;

    struct ChannelSource {
        rx: Arc<Mutex<mpsc::Receiver<(u64, String)>>>,
    }

    impl CaptionSource for ChannelSource {
        fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
            sink(CaptionEvent::Status(SourceStatus::Starting));
            sink(CaptionEvent::Status(SourceStatus::Ready));
            while !stop.is_stopped() {
                let next = self
                    .rx
                    .lock()
                    .expect("lock")
                    .recv_timeout(Duration::from_millis(10));
                if let Ok((id, text)) = next {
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
                        at: Timestamp::from_millis(1_795_700_005_000 + (id as i64) * 2_000),
                    }));
                }
            }
        }
    }

    let dir = TempDir::new("lf_t6_runtime");
    let meter = Arc::new(StubMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    ));
    let gate = Arc::new(SharedEngineGate::new(true, true).with_speaker(
        meter.clone(),
        SpeakerParams {
            translate_me: false,
            ..SpeakerParams::default()
        },
    ));
    assert!(!gate.translate_me());
    gate.set_mic_captions(true);
    gate.mic_switch().set_state(MicCaptionsState::On);

    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("translated live");
    let ui = Arc::new(RecordingUiSink::new());
    let (tx, rx) = mpsc::channel::<(u64, String)>();
    let rx = Arc::new(Mutex::new(rx));

    let cfg = AssemblyConfig {
        data_dir: dir.path(),
        config: Config {
            partial_translation: false,
            ..Default::default()
        },
        startup_notices: Vec::new(),
        translator: translator.clone(),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        notes_settings: rtt_core::SharedNotesSettings::new(
            rtt_core::Config::default().notes_settings(),
        ),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        clock: Arc::new(ManualClock::from_millis(1_795_700_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("lf-t6-live".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    };

    let rx_factory = Arc::clone(&rx);
    let (runtime, _cmd_sink) = AssembledRuntime::start_gated(
        cfg,
        Box::new(move || {
            Box::new(ChannelSource {
                rx: Arc::clone(&rx_factory),
            })
        }),
        ui.clone(),
        Arc::clone(&gate),
    )
    .expect("start_gated");

    // 1. translate_me == false -> skips Speaker::Me translation.
    tx.send((1, "Skipped self line.".to_string())).unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        ui.entries()
            .iter()
            .any(|e| e.id == SentenceId(1) && e.state == EntryState::Done)
    }));
    assert_eq!(translator.call_count(), 0);

    // 2. Flip gate live -> next Speaker::Me sentence is translated.
    gate.set_translate_me(true);
    assert!(gate.translate_me());
    tx.send((2, "Translated self line.".to_string())).unwrap();
    assert!(wait_until(Duration::from_secs(2), || {
        ui.entries().iter().any(|e| {
            e.id == SentenceId(2)
                && e.state == EntryState::Done
                && e.translation.as_deref() == Some("translated live")
        })
    }));
    assert_eq!(translator.call_count(), 1);

    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
}

/// Mic-off meter that only serves system-output PCM and counts how it was opened (M3).
#[derive(Default)]
struct SystemVoiceMeter {
    starts: AtomicUsize,
    sys_only_starts: AtomicUsize,
}

impl ActivityMeter for SystemVoiceMeter {
    fn start(&self) -> Result<(), AudioError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn start_system_only(&self) -> Result<(), AudioError> {
        self.sys_only_starts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {}

    fn is_running(&self, source: CaptureSource) -> bool {
        source == CaptureSource::SystemOutput
    }

    fn activity(&self, _source: CaptureSource, _from: Timestamp, _to: Timestamp) -> Activity {
        Activity::default()
    }

    fn take_failure(&self) -> Option<AudioError> {
        None
    }

    fn system_pcm_16k(&self, _from: Timestamp, _to: Timestamp, _max_ms: u64) -> Vec<f32> {
        vec![0.1; 16_000]
    }
}

struct FixedEmbedder {
    warmed: Arc<AtomicBool>,
}

impl SpeakerEmbedder for FixedEmbedder {
    fn warm_up(&self) -> Result<(), String> {
        self.warmed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn embed(&self, _pcm: &[f32]) -> Result<Vec<f32>, String> {
        Ok(vec![1.0, 0.0, 0.0])
    }
}

#[derive(Default)]
struct MemoryProfiles {
    saves: Mutex<Vec<Vec<SpeakerProfile>>>,
}

impl SpeakerProfileStore for MemoryProfiles {
    fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>) {
        (Vec::new(), Vec::new())
    }

    fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String> {
        self.saves.lock().expect("saves").push(profiles.to_vec());
        Ok(())
    }
}

/// Emits one closed remote sentence once the speaker model has warmed up.
struct AfterWarmUpSource {
    warmed: Arc<AtomicBool>,
}

impl CaptionSource for AfterWarmUpSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        sink(CaptionEvent::Status(SourceStatus::Starting));
        sink(CaptionEvent::Status(SourceStatus::Ready));
        assert!(wait_until(Duration::from_secs(2), || self
            .warmed
            .load(Ordering::SeqCst)));
        thread::sleep(Duration::from_millis(200));
        sink(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(1),
            text: "Remote voice sentence.".to_string(),
            phase: Phase::Closed,
            at: Timestamp::from_millis(1_795_700_005_000),
        }));
        while !stop.is_stopped() {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn latest_speakers(ui: &RecordingUiSink) -> Option<Vec<rtt_core::SpeakerSummary>> {
    ui.updates().into_iter().rev().find_map(|u| match u {
        UiUpdate::Speakers(list) => Some(list),
        _ => None,
    })
}

#[test]
fn m3_start_gated_labels_remote_speaker_with_mic_off_and_renames_it() {
    let dir = TempDir::new("m3_diarize");
    let meter = Arc::new(SystemVoiceMeter::default());
    let gate = Arc::new(
        SharedEngineGate::new(true, true).with_speaker(meter.clone(), SpeakerParams::default()),
    );
    let warmed = Arc::new(AtomicBool::new(false));
    let profiles = Arc::new(MemoryProfiles::default());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("Translated.");
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = AssemblyConfig {
        data_dir: dir.path(),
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
        clock: Arc::new(ManualClock::from_millis(1_795_700_000_000)),
        utc_offset: UtcOffset::UTC,
        session_id: Some("m3-diarize".to_string()),
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: Some(Arc::new(FixedEmbedder {
            warmed: Arc::clone(&warmed),
        })),
        speaker_profiles: Some(profiles.clone()),
        soniox_key: Default::default(),
        soniox_native_translate: Default::default(),
    };

    let source_warmed = Arc::clone(&warmed);
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        cfg,
        Box::new(move || {
            Box::new(AfterWarmUpSource {
                warmed: Arc::clone(&source_warmed),
            })
        }),
        ui.clone(),
        Arc::clone(&gate),
    )
    .expect("start_gated");

    // Mic: Off + diarization meters the system output only; the microphone is never opened.
    assert_eq!(meter.sys_only_starts.load(Ordering::SeqCst), 1);
    assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
    assert!(!gate.mic_switch().desired());

    assert!(wait_until(Duration::from_secs(3), || {
        latest_speakers(&ui).is_some_and(|list| list.len() == 1)
    }));
    let speaker = latest_speakers(&ui).expect("speakers")[0].clone();
    assert_eq!(speaker.label, "Speaker 1");
    let entry = ui
        .entries()
        .into_iter()
        .rev()
        .find(|e| e.id == SentenceId(1))
        .expect("entry 1");
    assert_eq!(entry.speaker, None);
    assert_eq!(entry.speaker_label.as_deref(), Some("Speaker 1"));

    cmd_sink(UiCommand::RenameSpeaker {
        cluster_id: speaker.cluster_id,
        name: "Alice".to_string(),
    });
    assert!(wait_until(Duration::from_secs(2), || {
        latest_speakers(&ui).is_some_and(|list| list.first().is_some_and(|s| s.label == "Alice"))
            && !profiles.saves.lock().expect("saves").is_empty()
    }));

    let _ = runtime.shutdown();
    assert_eq!(meter.starts.load(Ordering::SeqCst), 0);
}

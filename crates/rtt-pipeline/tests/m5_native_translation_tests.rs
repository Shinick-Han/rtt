//! M5: source-side (Soniox) translation, provider speaker hints and Room-mode speakers in
//! `PipelineEngine` (`docs/m5-soniox-room-plan.md` sections 2.1-2.3).

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    AudioOrigin, BriefOutput, BriefRequest, CancelToken, CaptionEvent, Config, EntryState,
    FixedAvailability, KeynoteOutput, KeynoteRequest, LlmError, LogEntry, NoteTaker, NotesExport,
    NotesSettings, Phase, SecretText, SentenceId, SentenceUpdate, SharedNotesSettings, Speaker,
    SpeakerEmbedder, SpeakerProfile, SpeakerProfileStore, StopToken, SttBackend, SummaryOutput,
    SummaryRequest, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    InlineSpawner, PipelineDeps, PipelineDriver, SpeakerAttribution, TranslationSwitch,
    DEFAULT_MAX_RETAINED_SENTENCES, MISSING_KEY_NOTICE, MISSING_KEY_REPLY_MESSAGE,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, CaptureSource, MicCaptionMode, MicCaptionsState,
    MicCaptionsSwitch, SharedSonioxKey, SpeakerParams,
};
use rtt_store::{DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

const ENGLISH: &str = "The build is ready for review.";
const VOICE_A: [f32; 2] = [1.0, 0.0];
const VOICE_B: [f32; 2] = [0.0, 1.0];

struct EchoEmbedder;

impl SpeakerEmbedder for EchoEmbedder {
    fn embed(&self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        Ok(pcm.to_vec())
    }
}

#[derive(Default)]
struct Profiles(Mutex<Vec<Vec<SpeakerProfile>>>);

impl SpeakerProfileStore for Profiles {
    fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>) {
        (Vec::new(), Vec::new())
    }

    fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String> {
        self.0.lock().unwrap().push(profiles.to_vec());
        Ok(())
    }
}

/// Both devices run; only one of them is loud, and each buffers its own voice.
#[derive(Default)]
struct Meter {
    mic_loud: AtomicBool,
    judged: AtomicUsize,
    system_voice: Mutex<Vec<f32>>,
    mic_voice: Mutex<Vec<f32>>,
    pcm_sources: Mutex<Vec<CaptureSource>>,
}

impl ActivityMeter for Meter {
    fn start(&self) -> Result<(), AudioError> {
        Ok(())
    }

    fn stop(&self) {}

    fn is_running(&self, _: CaptureSource) -> bool {
        true
    }

    fn take_failure(&self) -> Option<AudioError> {
        None
    }

    fn activity(&self, source: CaptureSource, from: Timestamp, to: Timestamp) -> Activity {
        self.judged.fetch_add(1, Ordering::SeqCst);
        let covered_ms = to.saturating_elapsed_ms(from);
        let loud = (source == CaptureSource::Microphone) == self.mic_loud.load(Ordering::SeqCst);
        Activity {
            voiced_ms: if loud { covered_ms } else { 0 },
            covered_ms,
        }
    }

    fn pcm_16k(
        &self,
        source: CaptureSource,
        _from: Timestamp,
        _to: Timestamp,
        _max_ms: u64,
    ) -> Vec<f32> {
        self.pcm_sources.lock().unwrap().push(source);
        match source {
            CaptureSource::SystemOutput => self.system_voice.lock().unwrap().clone(),
            CaptureSource::Microphone => self.mic_voice.lock().unwrap().clone(),
        }
    }
}

#[derive(Default)]
struct BriefRecorder(Mutex<Vec<BriefRequest>>);

impl NoteTaker for BriefRecorder {
    fn keynotes(&self, _: &KeynoteRequest, _: &CancelToken) -> Result<KeynoteOutput, LlmError> {
        Ok(KeynoteOutput {
            items: Vec::new(),
            usage: Usage::default(),
        })
    }

    fn summarize(
        &self,
        _: &SummaryRequest,
        _: &mut dyn FnMut(&str),
        _: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        Ok(SummaryOutput {
            markdown: "## Overview\nShip it.".to_string(),
            usage: Usage::default(),
        })
    }

    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        self.0.lock().unwrap().push(req.clone());
        Ok(BriefOutput {
            decisions: Vec::new(),
            actions: Vec::new(),
            questions: Vec::new(),
        })
    }
}

struct Opts {
    backend: SttBackend,
    llm_key: bool,
    soniox_key: bool,
    mic_mode: MicCaptionMode,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            backend: SttBackend::Soniox,
            llm_key: true,
            soniox_key: true,
            mic_mode: MicCaptionMode::Off,
        }
    }
}

struct Harness {
    driver: PipelineDriver<InlineSpawner>,
    store: DataStore,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    ui: Arc<RecordingUiSink>,
    meter: Arc<Meter>,
    profiles: Arc<Profiles>,
    briefs: Arc<BriefRecorder>,
    native: Arc<AtomicBool>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.store.data_dir());
    }
}

impl Harness {
    fn new(tag: &str, opts: Opts) -> Self {
        let dir = std::env::temp_dir().join(format!("rtt-m5-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = DataStore::with_offset(dir, "m5", UtcOffset::UTC);
        let clock = ManualClock::from_millis(1_796_000_000_000);
        let translator = Arc::new(FakeTranslator::new());
        let ui = Arc::new(RecordingUiSink::new());
        let meter = Arc::new(Meter::default());
        *meter.system_voice.lock().unwrap() = VOICE_A.to_vec();
        *meter.mic_voice.lock().unwrap() = VOICE_B.to_vec();
        let profiles = Arc::new(Profiles::default());
        let briefs = Arc::new(BriefRecorder::default());
        let native = Arc::new(AtomicBool::new(true));
        let key = opts
            .soniox_key
            .then(|| SecretText::new("soniox-test-key").unwrap());

        let mut deps = PipelineDeps::production(
            Config {
                stt_backend: opts.backend,
                partial_min_chars: 1,
                partial_interval_ms: 0,
                ..Config::default()
            },
            store.clone(),
            translator.clone(),
            Arc::new(FakeReplySuggester::new()),
            ui.clone(),
            StopToken::new(),
        )
        .with_llm_available(Arc::new(FixedAvailability(opts.llm_key)))
        .with_note_taker(briefs.clone())
        .with_notes_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: true,
        }))
        .with_diarizer(Arc::new(EchoEmbedder), profiles.clone())
        .with_mic_caption_mode(Arc::new(AtomicU8::new(opts.mic_mode as u8)))
        .with_soniox_native(native.clone(), SharedSonioxKey::new(key));
        deps.clock = Arc::new(clock.clone());

        let mic_switch = Arc::new(MicCaptionsSwitch::new());
        mic_switch.set_desired(true);
        mic_switch.set_state(MicCaptionsState::On);
        let mut driver = PipelineDriver::new_with_speaker(
            deps,
            Arc::new(InlineSpawner),
            TranslationSwitch::enabled(),
            Some(SpeakerAttribution {
                meter: meter.clone(),
                params: SpeakerParams::default(),
                mic_switch,
            }),
        );
        driver.tick();
        Self {
            driver,
            store,
            clock,
            translator,
            ui,
            meter,
            profiles,
            briefs,
            native,
        }
    }

    /// A natively translated system-audio update without a translation yet.
    fn update(&mut self, id: u64, text: &str, phase: Phase) -> SentenceUpdate {
        self.clock.advance_ms(1_000);
        let now = self.clock.current();
        SentenceUpdate {
            id: SentenceId(id),
            text: text.to_string(),
            phase,
            at: now,
            speech_window: Some((now.add_ms(-900), now)),
            detected_lang: None,
            translation: None,
            native_translation: true,
            speaker: Some(Speaker::Them),
            source_speaker: None,
            audio_origin: Some(AudioOrigin::System),
        }
    }

    fn send(&mut self, update: SentenceUpdate) {
        self.driver.send_caption(CaptionEvent::Sentence(update));
    }

    fn entry(&self, id: u64) -> LogEntry {
        self.ui
            .entries()
            .into_iter()
            .rev()
            .find(|e| e.id == SentenceId(id))
            .expect("entry")
    }

    fn notices(&self, text: &str) -> usize {
        self.ui
            .updates()
            .iter()
            .filter(|u| matches!(u, UiUpdate::Notice(n) if n == text))
            .count()
    }

    fn cluster_ids(&self) -> Vec<(u32, String)> {
        self.ui
            .updates()
            .into_iter()
            .rev()
            .find_map(|u| match u {
                UiUpdate::Speakers(list) => {
                    Some(list.into_iter().map(|s| (s.cluster_id, s.label)).collect())
                }
                _ => None,
            })
            .expect("speakers update")
    }
}

fn hinted(mut update: SentenceUpdate, hint: &str) -> SentenceUpdate {
    update.source_speaker = Some(hint.to_string());
    update
}

fn translated(mut update: SentenceUpdate, translation: &str) -> SentenceUpdate {
    update.translation = Some(translation.to_string());
    update
}

#[test]
fn native_translation_works_without_llm_key_and_applies_late_translations() {
    let mut h = Harness::new(
        "late",
        Opts {
            llm_key: false,
            ..Opts::default()
        },
    );
    let open = h.update(1, ENGLISH, Phase::Open);
    h.send(open.clone());
    assert_eq!(h.entry(1).state, EntryState::Open);

    // Only the translation changed: still shown, and exactly once.
    let before = h.ui.entries().len();
    h.send(translated(open.clone(), "partial tr"));
    h.send(translated(open.clone(), "partial tr"));
    assert_eq!(h.ui.entries().len(), before + 1);
    assert_eq!(h.entry(1).translation.as_deref(), Some("partial tr"));
    h.send(translated(open, "partial translation"));
    assert_eq!(
        h.entry(1).translation.as_deref(),
        Some("partial translation")
    );

    // Closed before its translation arrived, then closed again with it.
    let closed = h.update(2, ENGLISH, Phase::Closed);
    h.send(closed.clone());
    let entry = h.entry(2);
    assert_eq!((entry.state, entry.translation), (EntryState::Done, None));
    h.send(translated(closed, "late translation"));
    let entry = h.entry(2);
    assert_eq!(entry.state, EntryState::Done);
    assert_eq!(entry.translation.as_deref(), Some("late translation"));
    h.driver.tick();

    assert_eq!(h.translator.call_count(), 0);
    assert_eq!(h.notices(MISSING_KEY_NOTICE), 0);

    let history = h.store.load_recent_history(10).entries;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].translation.as_deref(), Some("late translation"));
    let mut models = Vec::new();
    for file in fs::read_dir(h.store.data_dir().join("history")).unwrap() {
        for line in fs::read_to_string(file.unwrap().path()).unwrap().lines() {
            models.push(line.contains("\"soniox-rt\""));
        }
    }
    assert_eq!((models[0], models.last()), (false, Some(&true)));

    // Replies still need the LLM key.
    h.driver.send_command(UiCommand::RequestReply);
    assert!(h.ui.updates().iter().any(
        |u| matches!(u, UiUpdate::Reply(r) if format!("{r:?}").contains(MISSING_KEY_REPLY_MESSAGE))
    ));
}

#[test]
fn missing_key_notice_returns_when_soniox_cannot_translate() {
    let no_llm = || Opts {
        llm_key: false,
        ..Opts::default()
    };
    let h = Harness::new(
        "nokey",
        Opts {
            soniox_key: false,
            ..no_llm()
        },
    );
    assert_eq!(h.notices(MISSING_KEY_NOTICE), 1);
    let h = Harness::new(
        "openai",
        Opts {
            backend: SttBackend::OpenAi,
            ..no_llm()
        },
    );
    assert_eq!(h.notices(MISSING_KEY_NOTICE), 1);

    // Switched from Native to LLM while running.
    let mut h = Harness::new("switch", no_llm());
    assert_eq!(h.notices(MISSING_KEY_NOTICE), 0);
    h.native.store(false, Ordering::Release);
    let mut update = h.update(1, ENGLISH, Phase::Closed);
    update.native_translation = false;
    h.send(update);
    assert_eq!(h.notices(MISSING_KEY_NOTICE), 1);
}

#[test]
fn two_way_translation_into_english_is_kept_and_never_sent_to_the_llm() {
    // "The review is done" in Korean, the target language: an LLM pass would skip it.
    const KOREAN: &str = "\u{B9AC}\u{BDF0} \u{B05D}\u{B0AC}\u{C5B4}\u{C694}";
    let mut h = Harness::new("two-way", Opts::default());
    for phase in [Phase::Open, Phase::Closed] {
        let mut update = translated(h.update(1, KOREAN, phase), "The review is done.");
        update.detected_lang = Some("ko".to_string());
        update.speaker = Some(Speaker::Me);
        update.audio_origin = Some(AudioOrigin::Mic);
        h.send(update);
        h.clock.advance_ms(5_000);
        h.driver.tick();
        let entry = h.entry(1);
        assert_eq!(entry.translation.as_deref(), Some("The review is done."));
        assert_eq!(entry.speaker, Some(Speaker::Me));
    }
    assert_eq!(h.entry(1).state, EntryState::Done);

    // An open sentence still waiting for its translation is not a partial candidate either.
    let open = h.update(2, ENGLISH, Phase::Open);
    h.send(open);
    h.clock.advance_ms(5_000);
    h.driver.tick();
    assert_eq!(h.translator.call_count(), 0);
}

#[test]
fn native_sentences_are_evicted_with_and_without_translation() {
    let mut h = Harness::new("evict", Opts::default());
    for id in 1..=(DEFAULT_MAX_RETAINED_SENTENCES as u64 + 20) {
        let mut update = h.update(id, ENGLISH, Phase::Closed);
        if id % 2 == 0 {
            update = translated(update, "translation");
        }
        h.send(update);
    }
    assert_eq!(
        h.driver.engine().retained_sentence_count(),
        DEFAULT_MAX_RETAINED_SENTENCES
    );
}

#[test]
fn late_native_translation_and_speaker_label_reach_the_note() {
    let mut h = Harness::new("notes", Opts::default());
    let open = hinted(h.update(1, ENGLISH, Phase::Open), "sys:1:1");
    h.send(open);
    let closed = hinted(h.update(1, ENGLISH, Phase::Closed), "sys:1:1");
    h.send(closed.clone());
    h.send(translated(closed, "late translation"));
    h.driver.send_command(UiCommand::RequestSummary);

    let briefs = h.briefs.0.lock().unwrap();
    assert_eq!(briefs.len(), 1);
    assert_eq!(briefs[0].lines.len(), 1);
    assert!(briefs[0].lines[0].text.contains("late translation"));
    assert_eq!(
        briefs[0].lines[0].speaker_label.as_deref(),
        Some("Speaker 1")
    );
}

#[test]
fn provider_hints_label_speakers_before_any_voice_and_skip_me_and_cleared_sentences() {
    let mut h = Harness::new("hints", Opts::default());
    h.meter.system_voice.lock().unwrap().clear();
    let first = hinted(h.update(1, ENGLISH, Phase::Open), "sys:1:1");
    h.send(first);
    assert_eq!(h.entry(1).speaker_label.as_deref(), Some("Speaker 1"));
    let second = hinted(h.update(2, ENGLISH, Phase::Closed), "sys:1:2");
    h.send(second);
    assert_eq!(h.entry(2).speaker_label.as_deref(), Some("Speaker 2"));

    // Without native translation the LLM still translates the labelled line.
    let mut third = hinted(h.update(3, ENGLISH, Phase::Closed), "sys:1:1");
    third.native_translation = false;
    h.send(third);
    assert_eq!(h.entry(3).speaker_label.as_deref(), Some("Speaker 1"));
    assert!(h.entry(3).translation.is_some());
    assert_eq!(h.translator.call_count(), 1);

    let mut me = hinted(h.update(4, ENGLISH, Phase::Closed), "mic:1:1");
    me.speaker = Some(Speaker::Me);
    h.send(me);
    assert_eq!(h.entry(4).speaker_label, None);
    assert_eq!(h.cluster_ids().len(), 2);

    h.driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(5),
    });
    let stale = hinted(h.update(3, ENGLISH, Phase::Closed), "sys:1:9");
    h.send(translated(stale, "late translation"));
    assert!(h.cluster_ids().is_empty());
}

#[test]
fn a_speaker_named_before_the_first_voiceprint_saves_the_voice_when_it_arrives() {
    let mut h = Harness::new("named", Opts::default());
    let open = hinted(h.update(1, ENGLISH, Phase::Open), "sys:1:1");
    h.send(open);
    let (cluster_id, _) = h.cluster_ids().remove(0);
    h.driver.send_command(UiCommand::RenameSpeaker {
        cluster_id,
        name: "Alice".to_string(),
    });
    assert!(h.profiles.0.lock().unwrap()[0][0].prototypes.is_empty());

    let closed = hinted(h.update(1, ENGLISH, Phase::Closed), "sys:1:1");
    h.send(closed);
    let saves = h.profiles.0.lock().unwrap().clone();
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[1][0].name, "Alice");
    assert_eq!(saves[1][0].prototypes, [VOICE_A.to_vec()]);
    assert_eq!(h.entry(1).speaker_label.as_deref(), Some("Alice"));
}

#[test]
fn separate_streams_keep_their_speaker_and_embed_their_own_audio() {
    let mut h = Harness::new(
        "streams",
        Opts {
            mic_mode: MicCaptionMode::Room,
            ..Opts::default()
        },
    );
    // Loudness alone would say Me.
    h.meter.mic_loud.store(true, Ordering::SeqCst);
    let system = h.update(1, ENGLISH, Phase::Closed);
    h.send(system);
    let mut room = h.update(2, ENGLISH, Phase::Closed);
    room.speaker = None;
    room.audio_origin = Some(AudioOrigin::Mic);
    h.send(room);

    assert_eq!(h.entry(1).speaker, Some(Speaker::Them));
    assert_eq!(h.entry(2).speaker, None);
    assert_eq!(h.meter.judged.load(Ordering::SeqCst), 0);
    assert_eq!(
        *h.meter.pcm_sources.lock().unwrap(),
        [CaptureSource::SystemOutput, CaptureSource::Microphone]
    );
    assert_eq!(h.entry(1).speaker_label.as_deref(), Some("Speaker 1"));
    assert_eq!(h.entry(2).speaker_label.as_deref(), Some("Speaker 2"));
}

#[test]
fn live_captions_room_separates_mic_speakers_and_rejudges_every_revision() {
    let live = |mode| Opts {
        backend: SttBackend::LiveCaptions,
        mic_mode: mode,
        ..Opts::default()
    };
    let plain = |h: &mut Harness, id, phase| {
        let mut update = h.update(id, ENGLISH, phase);
        update.native_translation = false;
        update.speaker = None;
        update.audio_origin = None;
        h.send(update);
    };

    let mut h = Harness::new("lc-room", live(MicCaptionMode::Room));
    h.meter.mic_loud.store(true, Ordering::SeqCst);
    plain(&mut h, 1, Phase::Open);
    plain(&mut h, 1, Phase::Closed);
    assert_eq!(h.entry(1).speaker, None);
    assert_eq!(h.entry(1).speaker_label.as_deref(), Some("Speaker 1"));

    // Judged as mic while open, but the finished sentence came from the speakers.
    plain(&mut h, 2, Phase::Open);
    h.meter.mic_loud.store(false, Ordering::SeqCst);
    plain(&mut h, 2, Phase::Closed);
    assert_eq!(h.entry(2).speaker, Some(Speaker::Them));
    assert_eq!(
        *h.meter.pcm_sources.lock().unwrap(),
        [CaptureSource::Microphone, CaptureSource::SystemOutput]
    );

    let mut h = Harness::new("lc-solo", live(MicCaptionMode::Solo));
    h.meter.mic_loud.store(true, Ordering::SeqCst);
    plain(&mut h, 1, Phase::Closed);
    assert_eq!(h.entry(1).speaker, Some(Speaker::Me));
    assert!(h.meter.pcm_sources.lock().unwrap().is_empty());
}

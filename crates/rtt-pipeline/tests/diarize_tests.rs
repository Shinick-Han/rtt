//! M3 diarization (`docs/m3-diarization-plan.md` section 2): `SpeakerTracker` online
//! clustering and profile re-identification, and its `PipelineEngine` wiring.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, Config, FixedAvailability, FixedLanguages, GlossaryEntry, LanguageSettings,
    LogEntry, NotesExport, NotesSettings, NullNoteSink, NullNoteTaker, Phase, SentenceId,
    SentenceUpdate, SharedNotesSettings, SpeakerEmbedder, SpeakerProfile, SpeakerProfileStore,
    SpeakerSummary, StopToken, Timestamp, UiCommand, UiUpdate, VaultContextSource,
    VaultGlossaryLoad,
};
use rtt_pipeline::{
    AssignOutcome, ManualSpawner, PipelineDeps, PipelineDriver, SpeakerAttribution, SpeakerTracker,
    TranslationSwitch, WorkerKind, MAX_EMBED_AUDIO_MS, MAX_PROTOTYPES_PER_PROFILE,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, CaptureSource, MicCaptionsSwitch, SpeakerParams,
};
use rtt_store::{load_recent_history, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

// ---------------------------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------------------------

/// Embedder whose voice embedding is the PCM itself, so a test scripts voices as audio.
struct EchoEmbedder {
    cached: bool,
    warm_up: Result<(), String>,
}

impl EchoEmbedder {
    fn ready() -> Self {
        Self {
            cached: true,
            warm_up: Ok(()),
        }
    }
}

impl SpeakerEmbedder for EchoEmbedder {
    fn warm_up(&self) -> Result<(), String> {
        self.warm_up.clone()
    }

    fn is_model_cached(&self) -> bool {
        self.cached
    }

    fn embed(&self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        Ok(pcm.to_vec())
    }
}

struct MemoryStore {
    profiles: Vec<SpeakerProfile>,
    saves: Mutex<Vec<Vec<SpeakerProfile>>>,
}

impl SpeakerProfileStore for MemoryStore {
    fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>) {
        (self.profiles.clone(), Vec::new())
    }

    fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String> {
        self.saves.lock().expect("saves").push(profiles.to_vec());
        Ok(())
    }
}

/// System-output-only meter (Mic Off) whose buffered PCM is the current scripted voice.
#[derive(Default)]
struct VoiceMeter {
    voice: Mutex<Vec<f32>>,
    pcm_calls: AtomicUsize,
}

impl ActivityMeter for VoiceMeter {
    fn start(&self) -> Result<(), AudioError> {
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

    fn system_pcm_16k(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32> {
        assert!(from < to);
        assert_eq!(max_ms, MAX_EMBED_AUDIO_MS);
        self.pcm_calls.fetch_add(1, Ordering::SeqCst);
        self.voice.lock().expect("voice").clone()
    }
}

#[derive(Default)]
struct FakeVault {
    searches: Mutex<Vec<Vec<String>>>,
}

impl VaultContextSource for FakeVault {
    fn load_glossary(&self) -> VaultGlossaryLoad {
        VaultGlossaryLoad {
            entries: Vec::new(),
            notice: None,
        }
    }

    fn search_background(&self, terms: &[String]) -> Vec<String> {
        self.searches.lock().expect("searches").push(terms.to_vec());
        vec![format!("[Vault] {}", terms.join(" / "))]
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("rtt-pipeline-diarize-{}-{seq}", std::process::id()));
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

// ---------------------------------------------------------------------------------------------
// Voices and harness
// ---------------------------------------------------------------------------------------------

const ALICE: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
const VOICE_A: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
const VOICE_B: [f32; 4] = [0.0, 0.0, 1.0, 0.0];
const VOICE_C: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Unit voice whose cosine with [`ALICE`] is `c`.
fn near_alice(c: f32) -> Vec<f32> {
    vec![c, (1.0 - c * c).sqrt(), 0.0, 0.0]
}

fn profile(name: &str, note: Option<&str>) -> SpeakerProfile {
    SpeakerProfile {
        id: format!("p-{}", name.to_lowercase()),
        name: name.to_string(),
        prototypes: vec![ALICE.to_vec()],
        note: note.map(str::to_string),
        updated_at: Timestamp::from_millis(1),
    }
}

/// Every raw history JSONL line under `dir`.
fn history_lines(dir: &std::path::Path) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in fs::read_dir(dir).expect("history dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            lines.extend(history_lines(&path));
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            let text = fs::read_to_string(&path).expect("history file");
            lines.extend(text.lines().map(str::to_string));
        }
    }
    lines
}

fn t0() -> Timestamp {
    Timestamp::from_millis(1_796_000_000_000)
}

struct Harness {
    driver: PipelineDriver<ManualSpawner>,
    spawner: Arc<ManualSpawner>,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    meter: Arc<VoiceMeter>,
    store: Arc<MemoryStore>,
}

struct Setup {
    profiles: Vec<SpeakerProfile>,
    embedder: EchoEmbedder,
    diarize: bool,
    vault: Option<Arc<FakeVault>>,
    history: Option<PathBuf>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            embedder: EchoEmbedder::ready(),
            diarize: true,
            vault: None,
            history: None,
        }
    }
}

impl Harness {
    fn new(setup: Setup) -> Self {
        let clock = ManualClock::new(t0());
        let spawner = Arc::new(ManualSpawner::new());
        let translator = Arc::new(FakeTranslator::new());
        let reply = Arc::new(FakeReplySuggester::new());
        let ui = Arc::new(RecordingUiSink::new());
        let meter = Arc::new(VoiceMeter::default());
        let store = Arc::new(MemoryStore {
            profiles: setup.profiles,
            saves: Mutex::new(Vec::new()),
        });
        let offset = UtcOffset::from_hms(9, 0, 0).expect("offset");
        let mut deps = PipelineDeps {
            config: Config {
                partial_translation: false,
                ..Config::default()
            },
            store: setup
                .history
                .map(|dir| DataStore::with_offset(dir, "s1", offset)),
            translator: translator.clone(),
            reply_suggester: reply.clone(),
            ui: ui.clone(),
            clock: Arc::new(clock.clone()),
            utc_offset: offset,
            stop: StopToken::new(),
            llm_available: Arc::new(FixedAvailability(true)),
            startup_notices: Vec::new(),
            history_load_limit: 0,
            languages: Arc::new(FixedLanguages(LanguageSettings::default())),
            note_taker: Arc::new(NullNoteTaker),
            note_sink: Arc::new(NullNoteSink),
            notes: SharedNotesSettings::new(NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            }),
            translate_me: None,
            glossary: Vec::new(),
            vault_context: setup.vault.map(|v| v as Arc<dyn VaultContextSource>),
            speaker_embedder: None,
            speaker_profiles: None,
            mic_caption_mode: Default::default(),
            soniox_native_translate: Default::default(),
            soniox_key: Default::default(),
        };
        if setup.diarize {
            deps = deps.with_diarizer(Arc::new(setup.embedder), store.clone());
        }
        // Mic Off: the meter is attached but Me/Them attribution is inactive.
        let attribution = SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(),
            mic_switch: Arc::new(MicCaptionsSwitch::new()),
        };
        let mut driver = PipelineDriver::new_with_speaker(
            deps,
            spawner.clone(),
            TranslationSwitch::enabled(),
            Some(attribution),
        );
        assert!(!driver.engine().is_speaker_attribution_active());
        driver.tick();
        let mut h = Self {
            driver,
            spawner,
            clock,
            translator,
            reply,
            ui,
            meter,
            store,
        };
        h.settle();
        h
    }

    /// Runs every queued worker task and feeds the results back until nothing is left.
    fn settle(&mut self) {
        loop {
            let ran = self.spawner.run_all();
            self.driver.drain_inbox();
            if ran == 0 && self.spawner.pending_count() == 0 {
                break;
            }
        }
    }

    /// One closed remote sentence spoken in `voice`, without running workers.
    fn say_queued(&mut self, id: u64, text: &str, voice: &[f32]) {
        self.clock.advance_ms(2_000);
        *self.meter.voice.lock().expect("voice") = voice.to_vec();
        self.driver
            .send_caption(CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(id),
                text: text.to_string(),
                phase: Phase::Closed,
                at: self.clock.current(),
            }));
    }

    fn say(&mut self, id: u64, text: &str, voice: &[f32]) {
        self.say_queued(id, text, voice);
        self.settle();
    }

    fn label_of(&self, id: u64) -> Option<String> {
        self.last_entry(id).speaker_label
    }

    fn last_entry(&self, id: u64) -> LogEntry {
        self.ui
            .entries()
            .into_iter()
            .rev()
            .find(|e| e.id == SentenceId(id))
            .expect("entry")
    }

    fn speaker_updates(&self) -> Vec<Vec<SpeakerSummary>> {
        self.ui
            .updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::Speakers(list) => Some(list),
                _ => None,
            })
            .collect()
    }

    fn speakers(&self) -> Vec<SpeakerSummary> {
        self.speaker_updates().pop().expect("speakers update")
    }

    fn cluster_of(&self, label: &str) -> u32 {
        self.speakers()
            .iter()
            .find(|s| s.label == label)
            .expect("speaker")
            .cluster_id
    }

    fn rename(&mut self, cluster_id: u32, name: &str) {
        self.driver.send_command(UiCommand::RenameSpeaker {
            cluster_id,
            name: name.to_string(),
        });
        self.settle();
    }

    fn reply_lines(&mut self) -> Vec<String> {
        self.driver.send_command(UiCommand::RequestReply);
        assert!(self.spawner.run_next_of(WorkerKind::Reply), "reply queued");
        self.settle();
        self.reply
            .requests()
            .last()
            .expect("reply request")
            .lines
            .clone()
    }

    fn saves(&self) -> Vec<Vec<SpeakerProfile>> {
        self.store.saves.lock().expect("saves").clone()
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Two remote speakers with the microphone off
// ---------------------------------------------------------------------------------------------

#[test]
fn mic_off_two_remote_speakers_are_separated_in_rows_speakers_reply_and_history() {
    let dir = TempDir::new();
    let mut h = Harness::new(Setup {
        history: Some(dir.0.clone()),
        ..Setup::default()
    });

    h.say(1, "Can we push the release?", &VOICE_A);
    h.say(2, "Only if QA signs off.", &VOICE_B);
    h.say(3, "Then let's wait for QA.", &VOICE_A);

    assert_eq!(h.label_of(1).as_deref(), Some("Speaker 1"));
    assert_eq!(h.label_of(2).as_deref(), Some("Speaker 2"));
    assert_eq!(h.label_of(3).as_deref(), Some("Speaker 1"));
    // Translation still completes on labelled rows.
    assert_eq!(
        h.last_entry(3).translation.as_deref(),
        Some("[ko] Then let's wait for QA.")
    );

    let speakers = h.speakers();
    assert_eq!(
        speakers
            .iter()
            .map(|s| (s.label.as_str(), s.tentative, s.sample_text.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Speaker 1", false, "Then let's wait for QA."),
            ("Speaker 2", false, "Only if QA signs off."),
        ]
    );

    assert_eq!(
        h.reply_lines(),
        [
            "Speaker 1: Can we push the release?",
            "Speaker 2: Only if QA signs off.",
            "Speaker 1: Then let's wait for QA.",
        ]
    );

    let history = load_recent_history(&dir.0, 10).entries;
    assert_eq!(
        history
            .iter()
            .map(|e| e.speaker_label.as_deref())
            .collect::<Vec<_>>(),
        [Some("Speaker 1"), Some("Speaker 2"), Some("Speaker 1")]
    );
}

// ---------------------------------------------------------------------------------------------
// 2. Naming a speaker
// ---------------------------------------------------------------------------------------------

#[test]
fn rename_relabels_past_rows_saves_profiles_and_merges_duplicate_speakers() {
    let dir = TempDir::new();
    let mut h = Harness::new(Setup {
        profiles: vec![profile("Alice", None)],
        history: Some(dir.0.clone()),
        ..Setup::default()
    });

    h.say(1, "Morning, everyone.", &near_alice(0.45));
    h.say(2, "Can we push the release?", &VOICE_B);
    h.say(3, "I think so.", &VOICE_B);
    assert_eq!(h.label_of(1).as_deref(), Some("Alice?"));
    assert_eq!(h.label_of(2).as_deref(), Some("Speaker 1"));

    // Blank names and unknown speakers change nothing.
    let speaker_1 = h.cluster_of("Speaker 1");
    h.rename(speaker_1, "   ");
    h.rename(999, "Alice");
    assert!(h.saves().is_empty());

    // "Speaker 1" is Alice: the existing profile is reused and the "Alice?" guess is folded in.
    h.rename(speaker_1, "  alice ");
    for id in 1..=3 {
        assert_eq!(h.label_of(id).as_deref(), Some("Alice"), "sentence {id}");
    }
    let speakers = h.speakers();
    assert_eq!(speakers.len(), 1);
    assert_eq!(speakers[0].label, "Alice");
    assert!(!speakers[0].tentative);

    let saves = h.saves();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].len(), 1);
    assert_eq!(saves[0][0].id, "p-alice");
    assert_eq!(saves[0][0].name, "Alice");
    // Saved prototype plus this session's three takes (under the cap of five).
    assert_eq!(saves[0][0].prototypes.len(), 4);
    assert_eq!(saves[0][0].updated_at, h.clock.current());

    let history = load_recent_history(&dir.0, 10).entries;
    assert!(history
        .iter()
        .all(|e| e.speaker_label.as_deref() == Some("Alice")));
    // Relabelling keeps the translation model recorded with each sentence.
    assert!(history_lines(&dir.0)
        .iter()
        .all(|line| !line.contains(r#""model":"""#)));
    assert_eq!(history.len(), 3);

    // A new name creates a new saved profile.
    h.say(4, "Hello from the other office.", &VOICE_C);
    assert_eq!(h.label_of(4).as_deref(), Some("Speaker 2"));
    h.rename(h.cluster_of("Speaker 2"), "Bob");
    assert_eq!(h.label_of(4).as_deref(), Some("Bob"));
    let saves = h.saves();
    assert_eq!(saves.len(), 2);
    let names: Vec<&str> = saves[1].iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Alice", "Bob"]);
    assert_eq!(saves[1][1].prototypes, [VOICE_C.to_vec()]);
}

// ---------------------------------------------------------------------------------------------
// 3. Returning speakers
// ---------------------------------------------------------------------------------------------

#[test]
fn saved_profiles_are_recognized_guessed_or_left_anonymous_by_threshold() {
    let at = Timestamp::from_millis(10);
    let mut tracker = SpeakerTracker::new(vec![profile("Alice", None)]);

    let out = tracker
        .assign(SentenceId(1), near_alice(0.55), "a".into(), at)
        .expect("assigned");
    assert_eq!(out.label, "Alice");
    assert_eq!(tracker.active_confirmed_speaker(), Some(("Alice", None)));

    tracker.clear_session();
    let out = tracker
        .assign(SentenceId(2), near_alice(0.45), "b".into(), at)
        .expect("assigned");
    assert_eq!(out.label, "Alice?");
    assert!(tracker.summaries()[0].tentative);
    assert_eq!(tracker.active_confirmed_speaker(), None);

    // Unknown voices are never taken for Alice and stay apart from each other.
    tracker.clear_session();
    let labels: Vec<String> = [near_alice(0.30), VOICE_B.to_vec(), VOICE_C.to_vec()]
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            tracker
                .assign(SentenceId(10 + i as u64), v, "c".into(), at)
                .expect("assigned")
                .label
        })
        .collect();
    assert_eq!(labels, ["Speaker 1", "Speaker 2", "Speaker 3"]);

    // Embeddings without a direction are ignored.
    assert!(tracker
        .assign(SentenceId(20), vec![0.0; 4], "d".into(), at)
        .is_none());
    assert!(tracker
        .assign(SentenceId(21), vec![f32::NAN; 4], "d".into(), at)
        .is_none());
}

#[test]
fn a_noisy_first_take_is_promoted_to_the_profile_on_the_second_take() {
    let mut tracker = SpeakerTracker::new(vec![profile("Alice", None)]);
    let first = tracker
        .assign(
            SentenceId(1),
            near_alice(0.30),
            "a".into(),
            Timestamp::from_millis(1),
        )
        .expect("assigned");
    assert_eq!(first.label, "Speaker 1");

    let second = tracker
        .assign(
            SentenceId(2),
            near_alice(0.90),
            "b".into(),
            Timestamp::from_millis(2),
        )
        .expect("assigned");
    assert_eq!(second.cluster_id, first.cluster_id);
    assert_eq!(second.label, "Alice");
    assert_eq!(second.updated_sentences, [SentenceId(1), SentenceId(2)]);
}

#[test]
fn profiles_keep_at_most_five_diverse_prototypes() {
    let mut tracker = SpeakerTracker::default();
    for i in 0..8u8 {
        let v = vec![1.0, f32::from(i) * 0.1, 0.0, 0.0];
        tracker.assign(
            SentenceId(u64::from(i)),
            v,
            "x".into(),
            Timestamp::from_millis(i64::from(i)),
        );
    }
    assert_eq!(tracker.summaries().len(), 1);
    let out = tracker
        .rename_cluster(1, "Carol", Timestamp::from_millis(99))
        .expect("renamed");
    assert_eq!(out.profiles[0].prototypes.len(), MAX_PROTOTYPES_PER_PROFILE);
    // Near-duplicates are dropped first, so the kept set still spans the spread.
    let spread: Vec<f32> = out.profiles[0].prototypes.iter().map(|p| p[1]).collect();
    assert!(spread.iter().any(|y| *y < 0.05), "{spread:?}");
    assert!(spread.iter().any(|y| *y > 0.5), "{spread:?}");
}

// ---------------------------------------------------------------------------------------------
// 4. Vault boost and profile note
// ---------------------------------------------------------------------------------------------

#[test]
fn confirmed_speaker_leads_vault_search_and_injects_profile_note() {
    let vault = Arc::new(FakeVault::default());
    let note = "VP Eng, prefers concise bullets";
    let mut h = Harness::new(Setup {
        profiles: vec![profile("Alice", Some(note))],
        vault: Some(vault.clone()),
        ..Setup::default()
    });

    h.say(1, "Can we ship the dashboard Friday?", &near_alice(0.9));
    assert_eq!(h.label_of(1).as_deref(), Some("Alice"));
    h.driver.tick();
    h.settle();
    let searches = vault.searches.lock().expect("searches").clone();
    assert_eq!(searches.last().expect("search")[0], "Alice");

    let ctx = {
        h.reply_lines();
        h.reply
            .requests()
            .last()
            .and_then(|r| r.prompt_context.clone())
            .expect("prompt context")
    };
    assert_eq!(
        ctx.glossary[0],
        GlossaryEntry {
            term: "Alice".to_string(),
            aliases: Vec::new(),
            note: Some(note.to_string()),
        }
    );

    // An anonymous speaker taking over ends the boost.
    h.say(2, "Friday works for the backend.", &VOICE_B);
    assert_eq!(h.label_of(2).as_deref(), Some("Speaker 1"));
    h.clock.advance_ms(20_000);
    h.driver.tick();
    h.settle();
    let searches = vault.searches.lock().expect("searches").clone();
    assert!(searches.len() >= 2);
    let last = searches.last().expect("search");
    assert!(
        !last.iter().any(|t| t == "Alice" || t == "Speaker 1"),
        "{last:?}"
    );
    h.reply_lines();
    let ctx = h
        .reply
        .requests()
        .last()
        .and_then(|r| r.prompt_context.clone());
    assert!(ctx.is_none_or(|c| c.glossary.iter().all(|e| e.term != "Alice")));
}

// ---------------------------------------------------------------------------------------------
// 5. ClearLive
// ---------------------------------------------------------------------------------------------

#[test]
fn clear_live_drops_in_flight_embeddings_and_keeps_saved_profiles() {
    let mut h = Harness::new(Setup {
        profiles: vec![profile("Alice", None)],
        ..Setup::default()
    });

    h.say_queued(1, "Before the clear.", &near_alice(0.9));
    assert_eq!(h.spawner.pending_io_count(), 1, "embedding queued");
    h.driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });
    h.settle();
    assert!(h.ui.entries().iter().all(|e| e.speaker_label.is_none()));
    assert_eq!(h.speakers(), Vec::<SpeakerSummary>::new());

    h.say(2, "After the clear.", &near_alice(0.9));
    assert_eq!(h.label_of(2).as_deref(), Some("Alice"));
    assert_eq!(h.speakers().len(), 1);
}

// ---------------------------------------------------------------------------------------------
// 6. Speaker model warm-up
// ---------------------------------------------------------------------------------------------

#[test]
fn failed_model_warm_up_notifies_once_and_keeps_translation_and_reply() {
    let mut h = Harness::new(Setup {
        embedder: EchoEmbedder {
            cached: false,
            warm_up: Err("network unreachable".to_string()),
        },
        ..Setup::default()
    });

    h.say(1, "Can we push the release?", &VOICE_A);
    h.say(2, "Only if QA signs off.", &VOICE_B);
    h.driver.tick();
    h.settle();

    assert_eq!(
        h.ui.notices(),
        [
            "Downloading speaker model (6.5 MB)...",
            "Speaker separation unavailable: network unreachable",
        ]
    );
    assert_eq!(h.meter.pcm_calls.load(Ordering::SeqCst), 0);
    assert_eq!(h.translator.call_count(), 2);
    assert_eq!(
        h.last_entry(2).translation.as_deref(),
        Some("[ko] Only if QA signs off.")
    );
    assert!(h.speaker_updates().is_empty());
    assert_eq!(
        h.reply_lines(),
        ["Can we push the release?", "Only if QA signs off."]
    );
}

#[test]
fn model_download_announces_start_and_ready() {
    let h = Harness::new(Setup {
        embedder: EchoEmbedder {
            cached: false,
            warm_up: Ok(()),
        },
        ..Setup::default()
    });
    assert_eq!(
        h.ui.notices(),
        [
            "Downloading speaker model (6.5 MB)...",
            "Speaker separation ready."
        ]
    );

    let cached = Harness::new(Setup::default());
    assert!(cached.ui.notices().is_empty());
}

// ---------------------------------------------------------------------------------------------
// 7. No diarizer
// ---------------------------------------------------------------------------------------------

#[test]
fn without_diarizer_nothing_changes() {
    let mut h = Harness::new(Setup {
        diarize: false,
        ..Setup::default()
    });

    h.say_queued(1, "Can we push the release?", &VOICE_A);
    assert_eq!(h.spawner.pending_io_count(), 0);
    h.settle();
    h.say(2, "Only if QA signs off.", &VOICE_B);
    h.driver.send_command(UiCommand::RenameSpeaker {
        cluster_id: 1,
        name: "Alice".to_string(),
    });
    h.settle();

    assert_eq!(h.meter.pcm_calls.load(Ordering::SeqCst), 0);
    assert!(h.ui.entries().iter().all(|e| e.speaker_label.is_none()));
    assert!(h.speaker_updates().is_empty());
    assert!(h.ui.notices().is_empty());
    assert!(h.saves().is_empty());
    assert_eq!(
        h.reply_lines(),
        ["Can we push the release?", "Only if QA signs off."]
    );
}

// ---------------------------------------------------------------------------------------------
// M5: provider speaker hints
// ---------------------------------------------------------------------------------------------

fn at(ms: i64) -> Timestamp {
    t0().add_ms(ms)
}

fn embed(t: &mut SpeakerTracker, id: u64, voice: &[f32]) -> AssignOutcome {
    let text = format!("Line {id}");
    t.assign(SentenceId(id), voice.to_vec(), text, at(id as i64))
        .expect("voice")
}

fn hint(t: &mut SpeakerTracker, id: u64, hint: &str) -> AssignOutcome {
    t.assign_hint(SentenceId(id), hint, format!("Line {id}"), at(id as i64))
}

fn ids(raw: &[u64]) -> Vec<SentenceId> {
    raw.iter().copied().map(SentenceId).collect()
}

#[test]
fn hinted_speaker_merges_into_the_matching_voice_without_duplicate_sentences() {
    let mut t = SpeakerTracker::default();
    let known = embed(&mut t, 1, &VOICE_A);

    // The source reconnected and calls the same person by a new id.
    let fresh = hint(&mut t, 2, "sys:2:1");
    assert_eq!(fresh.label, "Speaker 2");
    assert_eq!(hint(&mut t, 3, "sys:2:1").cluster_id, fresh.cluster_id);
    assert_eq!(hint(&mut t, 3, "sys:2:1").updated_sentences, ids(&[3]));

    let merged = embed(&mut t, 3, &VOICE_A);
    assert_eq!(merged.cluster_id, known.cluster_id);
    assert_eq!(merged.label, "Speaker 1");
    assert_eq!(merged.updated_sentences, ids(&[2, 3]));
    assert_eq!(merged.profiles_to_save, None);
    assert_eq!(t.summaries().len(), 1);

    // The hint moved along, and embedding an already hinted sentence adds nothing twice.
    assert_eq!(hint(&mut t, 4, "sys:2:1").cluster_id, known.cluster_id);
    embed(&mut t, 4, &VOICE_A);
    let renamed = t.rename_cluster(known.cluster_id, "Alice", at(9)).unwrap();
    assert_eq!(renamed.updated_sentences, ids(&[1, 2, 3, 4]));
}

#[test]
fn first_voice_of_a_hinted_speaker_checks_saved_profiles_for_all_its_sentences() {
    let mut t = SpeakerTracker::new(vec![profile("Alice", None)]);
    hint(&mut t, 1, "sys:1:1");
    hint(&mut t, 2, "sys:1:1");
    let known = embed(&mut t, 2, &ALICE);
    assert_eq!(known.label, "Alice");
    assert_eq!(known.updated_sentences, ids(&[1, 2]));
    assert_eq!(known.profiles_to_save, None);

    // A stranger keeps the label the hint gave.
    hint(&mut t, 3, "sys:1:2");
    let stranger = embed(&mut t, 3, &VOICE_C);
    assert_eq!(stranger.label, "Speaker 2");
    assert_eq!(t.summaries().len(), 2);
}

#[test]
fn voice_corrects_a_wrong_hint_but_an_unclear_voice_keeps_it() {
    let mut t = SpeakerTracker::default();
    for (id, name, voice) in [(1, "sys:1:1", &VOICE_A), (2, "sys:1:2", &VOICE_B)] {
        hint(&mut t, id, name);
        embed(&mut t, id, voice);
    }
    assert_eq!(hint(&mut t, 3, "sys:1:2").label, "Speaker 2");
    assert_eq!(embed(&mut t, 3, &VOICE_A).label, "Speaker 1");
    // A late update of the moved sentence repeats the hint, which still means Speaker 2.
    assert_eq!(hint(&mut t, 3, "sys:1:2").label, "Speaker 1");
    assert_eq!(hint(&mut t, 4, "sys:1:2").label, "Speaker 2");

    assert_eq!(embed(&mut t, 4, &VOICE_C).label, "Speaker 2");
    assert_eq!(t.summaries().len(), 2);
}

#[test]
fn naming_a_hinted_speaker_after_a_known_one_keeps_the_known_voice() {
    let mut t = SpeakerTracker::default();
    let known = embed(&mut t, 1, &VOICE_A);
    t.rename_cluster(known.cluster_id, "Alice", at(1)).unwrap();
    let fresh = hint(&mut t, 2, "sys:2:1");
    let renamed = t.rename_cluster(fresh.cluster_id, "alice", at(2)).unwrap();
    assert_eq!(renamed.updated_sentences, ids(&[1, 2]));

    let next = embed(&mut t, 3, &VOICE_A);
    assert_eq!(next.cluster_id, fresh.cluster_id);
    assert_eq!(next.label, "Alice");
    assert_eq!(t.summaries().len(), 1);
}

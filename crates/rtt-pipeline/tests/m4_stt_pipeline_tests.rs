use std::{
    fs,
    sync::{Arc, Mutex},
};

use rtt_core::{
    CaptionEvent, Config, EntryState, Lang, LanguageSettings, LanguageView, Phase, SentenceId,
    SentenceUpdate, SharedNotesSettings, Speaker, SpeakerEmbedder, StopToken, SttBackend,
    Timestamp, UiUpdate,
};
use rtt_pipeline::{
    lang_skip::should_skip_same_language, CostMeter, InlineSpawner, ManualSpawner, PipelineDeps,
    PipelineDriver, SpeakerAttribution, TranslationSwitch, WorkerKind, MAX_EMBED_AUDIO_MS,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, CaptureSource, MicCaptionsState, MicCaptionsSwitch,
    SpeakerParams,
};
use rtt_store::{DataStore, FileSpeakerStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

const KOREAN: &str = "이번 PR에서 WASAPI loopback fix 했어요"; // hangul-ok: M4 same-language skip test
const ENGLISH: &str = "The build is ready for review.";
const WINDOW: (Timestamp, Timestamp) = (Timestamp(2_000), Timestamp(2_500));

#[test]
fn same_language_uses_script_or_detected_prefix_and_guards_mixed_turns() {
    for (text, detected, target, expected) in [
        ("안녕하세요", None, Lang::Ko, true), // hangul-ok: M4 same-language skip test
        (KOREAN, None, Lang::Ko, true),
        (ENGLISH, None, Lang::Ko, false),
        ("가", None, Lang::Ko, false), // hangul-ok: M4 same-language skip test
        (
            "한국 one two three four five six seven", // hangul-ok: M4 same-language skip test
            None,
            Lang::Ko,
            true,
        ),
        (
            "한국 one two three four five six seven eight", // hangul-ok: M4 same-language skip test
            Some("KO"),
            Lang::Ko,
            false,
        ),
        (
            "one two three four PR에서 five six seven", // hangul-ok: M4 same-language skip test
            None,
            Lang::Ko,
            true,
        ),
        ("カナ", None, Lang::Ja, true),
        ("漢字", None, Lang::ZhHans, true),
        ("漢字かな", None, Lang::ZhHant, false),
        ("漢字한글", None, Lang::ZhHans, false), // hangul-ok: M4 same-language skip test
        ("漢字かな", Some("ZH-TW"), Lang::ZhHant, true),
        ("да", None, Lang::Ru, true),
        ("ok", Some("RU"), Lang::Ru, true),
        (ENGLISH, Some("en"), Lang::En, true),
        (ENGLISH, None, Lang::En, false),
        (ENGLISH, Some("EN-us"), Lang::Fr, false),
        (ENGLISH, Some("日"), Lang::En, false),
    ] {
        assert_eq!(
            should_skip_same_language(text, detected, target),
            expected,
            "{text}"
        );
    }
    for target in Lang::ALL {
        assert!(should_skip_same_language("OK", Some(target.code()), target));
    }
}

struct Session {
    store: DataStore,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    ui: Arc<RecordingUiSink>,
}

impl Session {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rtt-m4-{tag}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self {
            store: DataStore::with_offset(dir, "m4", UtcOffset::UTC),
            clock: ManualClock::from_millis(86_399_000),
            translator: Arc::new(FakeTranslator::new()),
            ui: Arc::new(RecordingUiSink::new()),
        }
    }

    fn deps(&self, backend: SttBackend) -> PipelineDeps {
        let config = Config {
            stt_backend: backend,
            partial_min_chars: 1,
            ..Config::default()
        };
        let notes = SharedNotesSettings::new(config.notes_settings());
        let mut deps = PipelineDeps::production(
            config,
            self.store.clone(),
            self.translator.clone(),
            Arc::new(FakeReplySuggester::new()),
            self.ui.clone(),
            StopToken::new(),
        )
        .with_notes_settings(notes);
        deps.clock = Arc::new(self.clock.clone());
        deps
    }

    fn sentence(&self, id: u64, text: &str, phase: Phase) -> SentenceUpdate {
        SentenceUpdate {
            id: SentenceId(id),
            at: self.clock.current(),
            text: text.into(),
            phase,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            speech_window: None,
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        fs::remove_dir_all(self.store.data_dir()).unwrap();
    }
}

struct WindowMeter;

impl ActivityMeter for WindowMeter {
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
        assert_eq!((from, to), WINDOW);
        Activity {
            voiced_ms: if source == CaptureSource::SystemOutput {
                500
            } else {
                0
            },
            covered_ms: 500,
        }
    }

    fn system_pcm_16k(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32> {
        assert_eq!((from, to), WINDOW);
        assert_eq!(max_ms, MAX_EMBED_AUDIO_MS);
        vec![1.0, 0.0]
    }
}

struct EchoEmbedder;

impl SpeakerEmbedder for EchoEmbedder {
    fn embed(&self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        Ok(pcm.to_vec())
    }
}

#[test]
fn streaming_skip_preserves_history_notes_and_diarization_using_reported_window() {
    let s = Session::new("window");
    let deps = s.deps(SttBackend::OpenAi).with_diarizer(
        Arc::new(EchoEmbedder),
        Arc::new(FileSpeakerStore::new(s.store.data_dir())),
    );
    let mic_switch = Arc::new(MicCaptionsSwitch::new());
    mic_switch.set_desired(true);
    mic_switch.set_state(MicCaptionsState::On);
    let attr = SpeakerAttribution {
        meter: Arc::new(WindowMeter),
        params: SpeakerParams {
            lag_min_ms: 300,
            lag_max_ms: 800,
            ..Default::default()
        },
        mic_switch,
    };
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(attr),
    );
    driver.tick();
    let mut open = s.sentence(1, KOREAN, Phase::Open);
    open.speech_window = Some(WINDOW);
    driver.send_caption(CaptionEvent::Sentence(open));
    s.clock.advance_ms(1_000);
    driver.tick();
    driver.send_caption(CaptionEvent::Sentence(s.sentence(1, KOREAN, Phase::Closed)));
    assert_eq!(s.translator.call_count(), 0);
    let entry = s.ui.entries().pop().unwrap();
    assert_eq!((entry.state, entry.translation), (EntryState::Done, None));
    assert_eq!(entry.speaker, Some(Speaker::Them));
    assert_eq!(entry.speaker_label.as_deref(), Some("Speaker 1"));
    let history = s.store.load_recent_history(10).entries;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].source, KOREAN);
    assert_eq!(history[0].translation, None);
    assert!(s
        .ui
        .updates()
        .iter()
        .any(|u| matches!(u, UiUpdate::Notes(v) if v.lines == 1)));

    // The legacy lag calculation for a caption at 2,800 ms gives the same expected window.
    for (id, window) in [
        (2, None),
        (3, Some((WINDOW.0, WINDOW.0))),
        (4, Some((WINDOW.1, WINDOW.0))),
    ] {
        let mut closed = s.sentence(id, KOREAN, Phase::Closed);
        closed.at = Timestamp(2_800);
        closed.speech_window = window;
        driver.send_caption(CaptionEvent::Sentence(closed));
        let entry = s.ui.entries().pop().unwrap();
        assert_eq!(entry.speaker, Some(Speaker::Them));
        assert_eq!(entry.speaker_label.as_deref(), Some("Speaker 1"));
    }
}

#[test]
fn translates_english_with_openai_and_korean_with_live_captions() {
    for (backend, text) in [
        (SttBackend::OpenAi, ENGLISH),
        (SttBackend::LiveCaptions, KOREAN),
    ] {
        let s = Session::new(backend.as_str());
        let mut driver = PipelineDriver::new(s.deps(backend), Arc::new(InlineSpawner));
        s.translator.push_ok("translated");
        driver.send_caption(CaptionEvent::Sentence(s.sentence(1, text, Phase::Closed)));
        assert_eq!(s.translator.call_count(), 1);
        let entry = s.ui.entries().pop().unwrap();
        assert_eq!(entry.state, EntryState::Done);
        assert_eq!(entry.translation.as_deref(), Some("translated"));
    }
}

#[test]
fn streaming_does_not_use_the_live_captions_locale_as_a_detected_language() {
    let s = Session::new("auto");
    let langs = rtt_core::FixedLanguages(LanguageSettings {
        heard: Some(Lang::En),
        target: Lang::En,
    });
    let deps = s.deps(SttBackend::OpenAi).with_languages(Arc::new(langs));
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(CaptionEvent::Sentence(s.sentence(1, KOREAN, Phase::Open)));
    assert_eq!(s.translator.call_count(), 1);
    driver.send_caption(CaptionEvent::Sentence(s.sentence(1, KOREAN, Phase::Closed)));
    driver.send_caption(CaptionEvent::Sentence(s.sentence(
        2,
        ENGLISH,
        Phase::Closed,
    )));
    assert_eq!(s.translator.call_count(), 3);
    for req in s.translator.requests() {
        assert_eq!((req.source, req.target), (None, Lang::En));
    }
}

#[test]
fn detected_language_survives_closure_and_can_be_corrected() {
    let s = Session::new("detection");
    let mut driver = PipelineDriver::new(s.deps(SttBackend::Soniox), Arc::new(InlineSpawner));
    let mut update = s.sentence(1, "PR", Phase::Open);
    update.detected_lang = Some("ko-KR".into());
    driver.send_caption(CaptionEvent::Sentence(update.clone()));
    update.phase = Phase::Closed;
    update.detected_lang = None;
    driver.send_caption(CaptionEvent::Sentence(update.clone()));
    assert_eq!(s.translator.call_count(), 0);
    for (code, calls) in [("en", 1), ("ko", 1), ("en", 2)] {
        update.detected_lang = Some(code.into());
        driver.send_caption(CaptionEvent::Sentence(update.clone()));
        assert_eq!(s.translator.call_count(), calls);
        assert_eq!(
            s.ui.entries().last().unwrap().translation.is_some(),
            code == "en"
        );
    }
}

#[test]
fn queued_closure_rechecks_target_and_ignores_its_earlier_partial() {
    struct Target(Mutex<Lang>);
    impl LanguageView for Target {
        fn current(&self) -> LanguageSettings {
            LanguageSettings {
                heard: None,
                target: *self.0.lock().unwrap(),
            }
        }
    }

    let s = Session::new("queued");
    let target = Arc::new(Target(Mutex::new(Lang::Ja)));
    let spawner = Arc::new(ManualSpawner::new());
    let deps = s.deps(SttBackend::OpenAi).with_languages(target.clone());
    let mut driver = PipelineDriver::new(deps, spawner.clone());
    driver.send_caption(CaptionEvent::Sentence(s.sentence(
        1,
        ENGLISH,
        Phase::Closed,
    )));
    driver.send_caption(CaptionEvent::Sentence(s.sentence(2, KOREAN, Phase::Open)));
    driver.send_caption(CaptionEvent::Sentence(s.sentence(2, KOREAN, Phase::Closed)));
    *target.0.lock().unwrap() = Lang::Ko;
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    assert!(!spawner.run_next_of(WorkerKind::TranslateClosed));
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();

    let entry =
        s.ui.entries()
            .into_iter()
            .rev()
            .find(|e| e.id == SentenceId(2))
            .unwrap();
    assert_eq!((entry.state, entry.translation), (EntryState::Done, None));
    assert_eq!(
        s.store
            .load_recent_history(2)
            .entries
            .last()
            .unwrap()
            .translation,
        None
    );
}

#[test]
fn billed_audio_emits_stats_immediately_and_persists_previous_day() {
    let s = Session::new("billing");
    let mut deps = s.deps(SttBackend::OpenAi);
    deps.config.max_hourly_usd = Some(0.1);
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.tick();
    let previous_day = driver.engine().cost_meter().current_day().to_owned();
    let bill = CaptionEvent::AudioBilled {
        audio_ms: 30_000,
        usd_micros: 1500,
    };
    for (expected_session, expected_hourly) in [(0.0015, 0.18), (0.003, 0.36)] {
        s.ui.clear();
        driver.send_caption(bill.clone());
        let stats =
            s.ui.updates()
                .into_iter()
                .find_map(|u| match u {
                    UiUpdate::Stats(stats) => Some(stats),
                    _ => None,
                })
                .unwrap();
        assert_eq!(stats.session_usd, expected_session);
        assert_eq!(stats.today_usd, 0.0015);
        assert!((stats.hourly_usd - expected_hourly).abs() < 1e-9);
        assert!(!stats.partial_translation_on);
        assert_eq!(
            (
                stats.translate_calls,
                stats.input_tokens,
                stats.output_tokens
            ),
            (0, 0, 0)
        );
        s.clock.advance_ms(1_000);
    }
    assert_eq!(s.store.load_usage().days[&previous_day], 0.0015);
}

#[test]
fn invalid_direct_charges_only_roll_the_day() {
    let mut meter = CostMeter::new(Default::default(), UtcOffset::UTC, Timestamp(0), 0.5);
    assert_eq!(
        meter.record_direct_usd(f64::NAN, Timestamp(86_400_000)),
        Some(("1970-01-01".to_string(), 0.5))
    );
    for usd in [0.0, -1.0, f64::INFINITY] {
        assert_eq!(meter.record_direct_usd(usd, Timestamp(86_400_001)), None);
    }
    assert_eq!((meter.session_usd(), meter.today_usd()), (0.0, 0.0));
    assert!(!meter.is_dirty());
}

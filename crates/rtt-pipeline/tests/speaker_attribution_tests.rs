use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, Config, EntryState, LogEntry, Phase, ReplyState, SentenceId, SentenceUpdate,
    Speaker, StopToken, Timestamp, TranslateOutput, UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, PipelineInput, SpeakerAttribution,
    TranslateKind, TranslationSwitch, WorkerKind, NO_CAPTIONS_MESSAGE,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, AudioErrorKind, CaptureSource, MicCaptionsState,
    MicCaptionsSwitch, SpeakerParams,
};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SP_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = SP_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-sp-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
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

fn sentence_ev(t_ms: i64, base: Timestamp, id: u64, text: &str, phase: Phase) -> CaptionEvent {
    CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(id),
        text: text.to_string(),
        phase,
        at: base.add_ms(t_ms),
    })
}

fn final_entries_by_id(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for entry in ui.entries() {
        map.insert(entry.id, entry);
    }
    map
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator,
        reply_suggester: reply,
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    }
}

struct ScriptedActivityMeter {
    sys_running: AtomicBool,
    mic_running: AtomicBool,
    sys_activity: Mutex<Activity>,
    mic_activity: Mutex<Activity>,
    failure: Mutex<Option<AudioError>>,
    recorded_windows: Mutex<Vec<(CaptureSource, Timestamp, Timestamp)>>,
}

impl ScriptedActivityMeter {
    fn new(sys: Activity, mic: Activity) -> Self {
        Self {
            sys_running: AtomicBool::new(true),
            mic_running: AtomicBool::new(true),
            sys_activity: Mutex::new(sys),
            mic_activity: Mutex::new(mic),
            failure: Mutex::new(None),
            recorded_windows: Mutex::new(Vec::new()),
        }
    }

    fn set_activities(&self, sys: Activity, mic: Activity) {
        *self.sys_activity.lock().expect("lock") = sys;
        *self.mic_activity.lock().expect("lock") = mic;
    }

    fn set_running(&self, sys: bool, mic: bool) {
        self.sys_running.store(sys, Ordering::SeqCst);
        self.mic_running.store(mic, Ordering::SeqCst);
    }

    fn inject_failure(&self, err: AudioError) {
        *self.failure.lock().expect("lock") = Some(err);
    }

    fn windows(&self) -> Vec<(CaptureSource, Timestamp, Timestamp)> {
        self.recorded_windows.lock().expect("lock").clone()
    }
}

impl ActivityMeter for ScriptedActivityMeter {
    fn start(&self) -> Result<(), AudioError> {
        self.set_running(true, true);
        Ok(())
    }

    fn stop(&self) {
        self.set_running(false, false);
    }

    fn is_running(&self, source: CaptureSource) -> bool {
        match source {
            CaptureSource::SystemOutput => self.sys_running.load(Ordering::SeqCst),
            CaptureSource::Microphone => self.mic_running.load(Ordering::SeqCst),
        }
    }

    fn activity(&self, source: CaptureSource, from: Timestamp, to: Timestamp) -> Activity {
        self.recorded_windows
            .lock()
            .expect("lock")
            .push((source, from, to));
        match source {
            CaptureSource::SystemOutput => *self.sys_activity.lock().expect("lock"),
            CaptureSource::Microphone => *self.mic_activity.lock().expect("lock"),
        }
    }

    fn take_failure(&self) -> Option<AudioError> {
        self.failure.lock().expect("lock").take()
    }
}

fn active_mic_switch() -> Arc<MicCaptionsSwitch> {
    let sw = Arc::new(MicCaptionsSwitch::new());
    sw.set_desired(true);
    sw.set_state(MicCaptionsState::On);
    sw
}

#[test]
fn sp1_preconditions_gate_attribution_and_never_erase_existing_speaker() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 800,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    ));
    let sw = Arc::new(MicCaptionsSwitch::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock,
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(),
            mic_switch: sw.clone(),
        }),
    );

    // 1. desired=false -> speaker=None.
    driver.send_caption(sentence_ev(1_000, base, 1, "Desired off.", Phase::Closed));
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(1)].speaker, None);

    // 2. desired=true, state=Pending -> speaker=None.
    sw.set_desired(true);
    sw.set_state(MicCaptionsState::Pending);
    driver.send_caption(sentence_ev(2_000, base, 2, "Still pending.", Phase::Closed));
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(2)].speaker, None);

    // 3. desired=true, state=On, mic not running -> speaker=None.
    sw.set_state(MicCaptionsState::On);
    meter.set_running(true, false);
    driver.send_caption(sentence_ev(3_000, base, 3, "Mic stopped.", Phase::Closed));
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(3)].speaker, None);

    // 4. All 4 preconditions true -> attributed as Them.
    meter.set_running(true, true);
    driver.send_caption(sentence_ev(4_000, base, 4, "All active.", Phase::Closed));
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(4)].speaker,
        Some(Speaker::Them)
    );

    // 5. Turn desired off -> existing speaker on #4 is preserved even on re-close, while #5 gets None.
    sw.set_desired(false);
    driver.send_caption(sentence_ev(4_500, base, 4, "All active.", Phase::Closed));
    driver.send_caption(sentence_ev(5_000, base, 5, "After off.", Phase::Closed));
    let map = final_entries_by_id(&ui);
    assert_eq!(map[&SentenceId(4)].speaker, Some(Speaker::Them));
    assert_eq!(map[&SentenceId(5)].speaker, None);
}

#[test]
fn sp2_sp3_sp5_rejudges_with_growth_window_and_emits_upsert_only_when_speaker_changes() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    ));
    let sw = active_mic_switch();
    let params = SpeakerParams {
        lag_min_ms: 300,
        lag_max_ms: 1_800,
        ..SpeakerParams::default()
    };

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params,
            mic_switch: sw,
        }),
    );

    // First update at t=5000 -> window [3200, 4700), speaker=Unknown -> 1 EntryUpsert.
    driver.send_caption(sentence_ev(5_000, base, 1, "Hello there", Phase::Open));
    assert_eq!(ui.entries().len(), 1);
    assert_eq!(ui.entries()[0].speaker, Some(Speaker::Unknown));

    // Repeated update with same text at t=5500 -> last_growth_at stays 5000, speaker stays Unknown
    // => SP-5: NO extra EntryUpsert!
    driver.send_caption(sentence_ev(5_500, base, 1, "Hello there", Phase::Open));
    assert_eq!(ui.entries().len(), 1);

    // Now meter reports Me; repeated update with same text re-judges -> speaker changes Unknown -> Me
    // => SP-5: EntryUpsert IS emitted!
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 700,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(5_800, base, 1, "Hello there", Phase::Open));
    assert_eq!(ui.entries().len(), 2);
    assert_eq!(ui.entries()[1].speaker, Some(Speaker::Me));

    // Text grows at t=6200 -> last_growth_at becomes 6200 -> window [3200, 5900).
    driver.send_caption(sentence_ev(
        6_200,
        base,
        1,
        "Hello there everyone",
        Phase::Open,
    ));
    let windows = meter.windows();
    let last_win = windows.last().expect("recorded window");
    assert_eq!(last_win.1, base.add_ms(3_200));
    assert_eq!(last_win.2, base.add_ms(5_900));
}

#[test]
fn sp6_me_skips_translation_drops_in_flight_and_resumes_if_rejudged_them() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("중간 번역");
    translator.push_ok("상대 최종 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    ));
    let sw = active_mic_switch();

    let deps = make_deps(
        Config {
            partial_translation: true,
            partial_min_chars: 10,
            partial_interval_ms: 500,
            ..Default::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::clone(&spawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(), // translate_me = false
            mic_switch: sw,
        }),
    );

    // 1. Sentence #1 is Me -> 0 translation tasks on Open or Closed; Closed emits Done(None).
    driver.send_caption(sentence_ev(
        1_000,
        base,
        1,
        "I am speaking right now",
        Phase::Open,
    ));
    driver.send_caption(sentence_ev(
        1_500,
        base,
        1,
        "I am speaking right now.",
        Phase::Closed,
    ));
    assert_eq!(spawner.pending_count(), 0);
    assert_eq!(translator.call_count(), 0);
    let s1 = &final_entries_by_id(&ui)[&SentenceId(1)];
    assert_eq!(s1.speaker, Some(Speaker::Me));
    assert_eq!(s1.state, EntryState::Done);
    assert_eq!(s1.translation, None);

    // 2. Sentence #2 starts as Unknown -> dispatches Partial (job 1), then re-judged Me on Closed.
    //    Late Ok result for job 1 must be dropped without overwriting Done(None)!
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(
        3_000,
        base,
        2,
        "Could be either speaker here",
        Phase::Open,
    ));
    assert_eq!(spawner.pending_count(), 1); // partial dispatched (job 1)

    // Re-judge as Me on close.
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(
        3_500,
        base,
        2,
        "Could be either speaker here.",
        Phase::Closed,
    ));
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(2)].state,
        EntryState::Done
    );
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(2)].translation, None);

    // Deliver late Ok result for job 1 -> must be dropped!
    driver.send(PipelineInput::TranslateResult {
        job_id: 1,
        sentence_id: SentenceId(2),
        seq: 3,
        kind: TranslateKind::Partial,
        source_text: "Could be either speaker here".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "LATE PARTIAL MUST DROP".to_string(),
            usage: Usage::default(),
            latency_ms: 20,
        }),
    });
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(2)].translation, None);
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(2)].state,
        EntryState::Done
    );

    // 3. Now sentence #2 re-judges as Them -> follows normal translation rules!
    meter.set_activities(
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(
        3_800,
        base,
        2,
        "Could be either speaker here.",
        Phase::Closed,
    ));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    let s2_after = &final_entries_by_id(&ui)[&SentenceId(2)];
    assert_eq!(s2_after.speaker, Some(Speaker::Them));
    assert_eq!(s2_after.state, EntryState::Done);
    assert!(s2_after.translation.is_some());
}

#[test]
fn sp7_reply_prefixes_speakers_trims_trailing_me_and_fails_when_no_them() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    ));
    let sw = active_mic_switch();

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(),
            mic_switch: sw.clone(),
        }),
    );

    // Only Me lines exist -> RequestReply fails with existing NO_CAPTIONS_MESSAGE and 0 LLM calls.
    driver.send_caption(sentence_ev(
        1_000,
        base,
        1,
        "Only me talking.",
        Phase::Closed,
    ));
    clock.set(base.add_ms(1_500));
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 0);
    assert!(ui.updates().iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));

    // Add Them (#2), Unknown (#3 -> treated as Them), Me (#4 trailing -> must be trimmed!).
    meter.set_activities(
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(
        2_000,
        base,
        2,
        "How was the game?",
        Phase::Closed,
    ));
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(3_000, base, 3, "Was it fun?", Phase::Closed));
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    );
    driver.send_caption(sentence_ev(
        4_000,
        base,
        4,
        "Trailing me line.",
        Phase::Closed,
    ));

    clock.set(base.add_ms(4_500));
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req_active = reply.requests().pop().expect("active reply req");
    assert_eq!(
        req_active.lines,
        vec![
            "Me: Only me talking.",
            "Them: How was the game?",
            "Them: Was it fun?",
        ]
    );

    // Turn SP-1 off -> collect_reply_lines returns exact raw lines (no prefixes, no trimming).
    sw.set_desired(false);
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 2);
    let req_inactive = reply.requests().pop().expect("inactive reply req");
    assert_eq!(
        req_inactive.lines,
        vec![
            "Only me talking.",
            "How was the game?",
            "Was it fun?",
            "Trailing me line.",
        ]
    );
}

#[test]
fn sp8_pipeline_persists_speaker_and_restores_in_history_loaded() {
    let dir = TempDir::new("sp8-pipeline");
    let base = parse_rfc3339_timestamp("2026-11-26T00:30:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    ));
    let sw = active_mic_switch();

    let deps1 = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::new(RecordingUiSink::new()),
        Some(DataStore::with_offset(dir.path(), "s1", kst())),
    );
    let mut driver1 = PipelineDriver::new_with_speaker(
        deps1,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(),
            mic_switch: sw,
        }),
    );

    driver1.send_caption(sentence_ev(1_000, base, 1, "Them said hi.", Phase::Closed));
    meter.set_activities(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    );
    driver1.send_caption(sentence_ev(2_000, base, 2, "I replied.", Phase::Closed));
    driver1.shutdown();

    // Restart pipeline and confirm HistoryLoaded restores both speakers.
    let ui2 = Arc::new(RecordingUiSink::new());
    let deps2 = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui2),
        Some(DataStore::with_offset(dir.path(), "s2", kst())),
    );
    let _driver2 = PipelineDriver::new(deps2, Arc::new(InlineSpawner));

    let loaded = ui2
        .updates()
        .into_iter()
        .find_map(|u| match u {
            UiUpdate::HistoryLoaded(entries) => Some(entries),
            _ => None,
        })
        .expect("HistoryLoaded emitted");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].speaker, Some(Speaker::Them));
    assert_eq!(loaded[1].speaker, Some(Speaker::Me));
    assert_eq!(load_recent_history(dir.path(), 10).entries.len(), 2);
}

#[test]
fn rt3_meter_failure_emits_notice_once_and_stops_attribution() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    ));
    let sw = active_mic_switch();

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter: meter.clone(),
            params: SpeakerParams::default(),
            mic_switch: sw,
        }),
    );

    // Before failure: attribution runs.
    driver.send_caption(sentence_ev(1_000, base, 1, "Before fail.", Phase::Closed));
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(1)].speaker,
        Some(Speaker::Them)
    );

    // Simulate device removal: mic stops running and take_failure returns an error.
    meter.set_running(true, false);
    meter.inject_failure(AudioError::new(
        AudioErrorKind::NoDevice,
        "mic device disconnected",
    ));
    driver.tick();
    driver.tick();

    let notices: Vec<String> = ui
        .notices()
        .into_iter()
        .filter(|n| n.starts_with("Speaker detection stopped:"))
        .collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("mic device disconnected"));

    // Attribution automatically stops because SP-1 checks is_running for both sources.
    driver.send_caption(sentence_ev(2_000, base, 2, "After fail.", Phase::Closed));
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(2)].speaker, None);
}

#[test]
fn lf_t6_live_translate_me_flag_toggles_me_translation_immediately() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("translated me");
    let ui = Arc::new(RecordingUiSink::new());
    let meter = Arc::new(ScriptedActivityMeter::new(
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 900,
            covered_ms: 1_500,
        },
    ));
    let translate_me = Arc::new(AtomicBool::new(false));
    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Default::default()
        },
        clock,
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    )
    .with_translate_me(Arc::clone(&translate_me));

    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(SpeakerAttribution {
            meter,
            params: SpeakerParams::default(),
            mic_switch: active_mic_switch(),
        }),
    );

    // 1. translate_me == false -> Me sentence skips translation.
    driver.send_caption(sentence_ev(
        2_000,
        base,
        1,
        "First own line.",
        Phase::Closed,
    ));
    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].speaker, Some(Speaker::Me));
    assert_eq!(entries[&SentenceId(1)].translation, None);
    assert_eq!(translator.call_count(), 0);

    // 2. Toggle live to true -> next Me sentence translates immediately; prior sentence untouched.
    translate_me.store(true, Ordering::Release);
    driver.send_caption(sentence_ev(
        4_000,
        base,
        2,
        "Second own line.",
        Phase::Closed,
    ));
    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].translation, None);
    assert_eq!(entries[&SentenceId(2)].speaker, Some(Speaker::Me));
    assert_eq!(
        entries[&SentenceId(2)].translation.as_deref(),
        Some("translated me")
    );
    assert_eq!(translator.call_count(), 1);

    // 3. Toggle live back to false -> next Me sentence skips translation again.
    translate_me.store(false, Ordering::Release);
    driver.send_caption(sentence_ev(
        6_000,
        base,
        3,
        "Third own line.",
        Phase::Closed,
    ));
    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(3)].speaker, Some(Speaker::Me));
    assert_eq!(entries[&SentenceId(3)].translation, None);
    assert_eq!(translator.call_count(), 1);
}

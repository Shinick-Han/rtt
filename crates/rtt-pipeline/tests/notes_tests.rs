//! Deterministic unit and integration tests for pipeline notes & summaries
//! (`notes-plan` NT-3, NT-4 truncation, 3.1-3.3, 4.7 N-C3..N-C5, 5.2 N-E1..N-E7).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use rtt_core::{
    CancelToken, CaptionEvent, Clock, Config, KeynoteOutput, KeynoteRequest, LlmAvailability,
    LlmError, NoteEvent, NoteSink, NoteTaker, NotesExport, NotesSettings, NotesView, Phase, Price,
    SentenceId, SentenceUpdate, SharedNotesSettings, StopToken, SummaryOutput, SummaryRequest,
    SummaryState, Timestamp, UiCommand, UiUpdate, Usage, NOTES_MAX_TRANSCRIPT_CHARS,
};
use rtt_pipeline::{
    format_summary_saved_notice, spawn_pipeline, InlineSpawner, ManualSpawner, PipelineDeps,
    PipelineDriver, PipelineInput, TranslationSwitch, WorkerKind, MISSING_KEY_REPLY_MESSAGE,
    NO_CAPTIONS_TO_SUMMARIZE_MESSAGE,
};
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

struct RecordingNoteSink {
    events: Mutex<Vec<NoteEvent>>,
}

impl RecordingNoteSink {
    fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
        }
    }

    fn events(&self) -> Vec<NoteEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl NoteSink for RecordingNoteSink {
    fn send(&self, event: NoteEvent) {
        self.events.lock().unwrap().push(event);
    }
}

type ScriptedSummaryItem = (Vec<String>, Result<SummaryOutput, LlmError>);

struct ScriptedNoteTaker {
    keynote_responses: Mutex<VecDeque<Result<KeynoteOutput, LlmError>>>,
    summary_responses: Mutex<VecDeque<ScriptedSummaryItem>>,
    keynote_requests: Mutex<Vec<KeynoteRequest>>,
    summary_requests: Mutex<Vec<SummaryRequest>>,
    cancel_tokens: Mutex<Vec<CancelToken>>,
}

impl ScriptedNoteTaker {
    fn new() -> Self {
        Self {
            keynote_responses: Mutex::new(VecDeque::new()),
            summary_responses: Mutex::new(VecDeque::new()),
            keynote_requests: Mutex::new(Vec::new()),
            summary_requests: Mutex::new(Vec::new()),
            cancel_tokens: Mutex::new(Vec::new()),
        }
    }

    fn push_keynotes_ok(&self, items: Vec<&str>, usage: Usage) {
        self.keynote_responses
            .lock()
            .unwrap()
            .push_back(Ok(KeynoteOutput {
                items: items.into_iter().map(str::to_string).collect(),
                usage,
            }));
    }

    fn push_keynotes_err(&self, err: LlmError) {
        self.keynote_responses.lock().unwrap().push_back(Err(err));
    }

    fn push_summary_ok(&self, deltas: Vec<&str>, markdown: &str, usage: Usage) {
        self.summary_responses.lock().unwrap().push_back((
            deltas.into_iter().map(str::to_string).collect(),
            Ok(SummaryOutput {
                markdown: markdown.to_string(),
                usage,
            }),
        ));
    }

    fn push_summary_err(&self, err: LlmError) {
        self.summary_responses
            .lock()
            .unwrap()
            .push_back((Vec::new(), Err(err)));
    }

    fn keynote_requests(&self) -> Vec<KeynoteRequest> {
        self.keynote_requests.lock().unwrap().clone()
    }

    fn summary_requests(&self) -> Vec<SummaryRequest> {
        self.summary_requests.lock().unwrap().clone()
    }
}

impl NoteTaker for ScriptedNoteTaker {
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        self.keynote_requests.lock().unwrap().push(req.clone());
        self.cancel_tokens.lock().unwrap().push(cancel.clone());
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }
        self.keynote_responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                Ok(KeynoteOutput {
                    items: vec!["Default keynote".to_string()],
                    usage: Usage::default(),
                })
            })
    }

    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        self.summary_requests.lock().unwrap().push(req.clone());
        self.cancel_tokens.lock().unwrap().push(cancel.clone());
        if cancel.is_cancelled() {
            return Err(LlmError::Cancelled);
        }
        let (deltas, res) = self
            .summary_responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                (
                    Vec::new(),
                    Ok(SummaryOutput {
                        markdown: "## Overview\nSummary body.".to_string(),
                        usage: Usage::default(),
                    }),
                )
            });
        for d in deltas {
            on_delta(&d);
        }
        res
    }

    fn brief(&self, _req: &rtt_core::BriefRequest) -> Result<rtt_core::BriefOutput, LlmError> {
        Err(LlmError::MissingKey)
    }
}

struct ToggleAvailability(AtomicBool);

impl ToggleAvailability {
    fn new(on: bool) -> Self {
        Self(AtomicBool::new(on))
    }

    fn set(&self, on: bool) {
        self.0.store(on, Ordering::SeqCst);
    }
}

impl LlmAvailability for ToggleAvailability {
    fn available(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn closed_ev(id: u64, text: &str, at: Timestamp) -> CaptionEvent {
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
        phase: Phase::Closed,
        at,
    })
}

fn notes_views(ui: &RecordingUiSink) -> Vec<NotesView> {
    ui.updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Notes(v) => Some(v),
            _ => None,
        })
        .collect()
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    ui: Arc<RecordingUiSink>,
    note_taker: Arc<dyn NoteTaker>,
    note_sink: Arc<dyn NoteSink>,
    notes: SharedNotesSettings,
    llm_available: Arc<dyn LlmAvailability>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store: None,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available,
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker,
        note_sink,
        notes,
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

#[test]
fn nt3_auto_keynotes_respects_all_3_2_conditions_and_thresholds() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });
    let avail = Arc::new(ToggleAvailability::new(true));
    let switch = TranslationSwitch::enabled();

    let cfg = Config {
        partial_translation: false,
        notes_interval_s: 120,
        ..Config::default()
    };
    let deps = make_deps(
        cfg,
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings.clone(),
        avail.clone(),
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::new(InlineSpawner), switch.clone());

    // 1. Fewer than 5 lines -> never dispatches even after 120s.
    for i in 1..=4 {
        driver.send_caption(closed_ev(i, &format!("Line {i}."), clock.now()));
        clock.advance_ms(1_000);
    }
    clock.advance_ms(130_000);
    driver.tick();
    assert!(taker.keynote_requests().is_empty());

    // 2. 5th line arrives, but notes_enabled is OFF -> still does not dispatch.
    settings.set_enabled(false);
    driver.send_caption(closed_ev(5, "Line 5.", clock.now()));
    driver.tick();
    assert!(taker.keynote_requests().is_empty());

    // 3. Re-enable notes, but TranslationSwitch is OFF -> does not dispatch.
    settings.set_enabled(true);
    switch.set(false);
    driver.tick();
    assert!(taker.keynote_requests().is_empty());

    // 4. Re-enable translation, but llm_available is FALSE -> does not dispatch.
    switch.set(true);
    avail.set(false);
    driver.tick();
    assert!(taker.keynote_requests().is_empty());

    // 5. Restore key -> all conditions true (>= 5 lines and >= 120s elapsed) -> dispatches!
    avail.set(true);
    let last_ts = clock.now();
    taker.push_keynotes_ok(
        vec!["Key point one"],
        Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 100,
            cached_input_tokens: 0,
            output_tokens: 20,
        },
    );
    driver.tick();
    assert_eq!(taker.keynote_requests().len(), 1);
    assert_eq!(taker.keynote_requests()[0].lines.len(), 5);

    let views = notes_views(&ui);
    let last_view = views.last().expect("notes view");
    assert_eq!(last_view.keynotes.len(), 1);
    assert_eq!(last_view.keynotes[0].text, "Key point one");
    assert!(!last_view.updating);
    // Timestamp matches batch's last sentence timestamp.
    assert!(last_view.keynotes[0].at.as_millis() <= last_ts.as_millis());

    // 6. Fast-path: 40 new closed lines trigger immediately without waiting 120s.
    taker.push_keynotes_ok(vec!["Fast batch keynote"], Usage::default());
    for i in 6..=44 {
        driver.send_caption(closed_ev(i, &format!("Fast line {i}."), clock.now()));
    }
    assert_eq!(taker.keynote_requests().len(), 1, "39 lines should wait");
    driver.send_caption(closed_ev(45, "Fast line 45.", clock.now()));
    assert_eq!(
        taker.keynote_requests().len(),
        2,
        "40th line should trigger immediately"
    );
    assert_eq!(
        taker.keynote_requests()[1].existing,
        vec!["Key point one".to_string()]
    );
    assert_eq!(taker.keynote_requests()[1].lines.len(), 40);

    // 7. NoteEvent ordering: Started once, then Keynotes x 2.
    let events = sink.events();
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0], NoteEvent::Started { .. }));
    assert!(matches!(events[1], NoteEvent::Keynotes { .. }));
    assert!(matches!(events[2], NoteEvent::Keynotes { .. }));
}

#[test]
fn nt3_keynote_three_consecutive_failures_notify_once_and_reset_on_success() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });

    let cfg = Config {
        partial_translation: false,
        notes_interval_s: 30,
        ..Config::default()
    };
    let deps = make_deps(
        cfg,
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings,
        Arc::new(ToggleAvailability::new(true)),
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    for i in 1..=5 {
        driver.send_caption(closed_ev(i, &format!("Sentence {i}."), clock.now()));
    }

    let long_err = "x".repeat(200);
    for _ in 0..4 {
        taker.push_keynotes_err(LlmError::Network(long_err.clone()));
    }
    taker.push_keynotes_ok(vec!["Recovered point"], Usage::default());

    // Failures 1 and 2: no notice yet, same 5 lines retried.
    for attempt in 1..=2 {
        clock.advance_ms(30_000);
        driver.tick();
        assert_eq!(taker.keynote_requests().len(), attempt);
        assert_eq!(taker.keynote_requests()[attempt - 1].lines.len(), 5);
        assert!(ui.notices().is_empty());
    }

    // Failure 3: N-C5 notice emitted once, error truncated <= 120 chars.
    clock.advance_ms(30_000);
    driver.tick();
    assert_eq!(taker.keynote_requests().len(), 3);
    assert_eq!(ui.notices().len(), 1);
    let notice = &ui.notices()[0];
    assert!(notice.starts_with("Could not update notes: "));
    let err_part = notice.strip_prefix("Could not update notes: ").unwrap();
    assert!(err_part.chars().count() <= 120);

    // Failure 4: keeps retrying on interval, does NOT spam a second notice.
    clock.advance_ms(30_000);
    driver.tick();
    assert_eq!(taker.keynote_requests().len(), 4);
    assert_eq!(ui.notices().len(), 1);

    // Attempt 5 succeeds: retries the same 5 lines and resets consecutive failure counter.
    clock.advance_ms(30_000);
    driver.tick();
    assert_eq!(taker.keynote_requests().len(), 5);
    assert_eq!(taker.keynote_requests()[4].lines.len(), 5);

    // Add 5 new lines and trigger 3 more consecutive failures -> notice emitted again after reset.
    for i in 6..=10 {
        driver.send_caption(closed_ev(i, &format!("Later sentence {i}."), clock.now()));
    }
    for _ in 0..3 {
        taker.push_keynotes_err(LlmError::Timeout);
        clock.advance_ms(30_000);
        driver.tick();
    }
    assert_eq!(ui.notices().len(), 2);
}

#[test]
fn nt3_f8_summary_empty_missing_key_in_flight_ignore_reappend_and_delta_throttle() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    // Live notes OFF + Transcribe mode -> F8 still works whenever key is present (3.3).
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });
    let avail = Arc::new(ToggleAvailability::new(true));
    let switch = TranslationSwitch::new(false);

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings,
        avail.clone(),
    );
    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new_gated(deps, Arc::clone(&spawner), switch);

    // 1. F8 with no captions -> N-C3 failure.
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(
        notes_views(&ui).last().unwrap().summary,
        SummaryState::Failed {
            message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
        }
    );

    // 2. Add a closed line, remove key -> F8 fails with MISSING_KEY_REPLY_MESSAGE.
    driver.send_caption(closed_ev(1, "We decided to ship on Friday.", clock.now()));
    avail.set(false);
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(
        notes_views(&ui).last().unwrap().summary,
        SummaryState::Failed {
            message: MISSING_KEY_REPLY_MESSAGE.to_string(),
        }
    );

    // 3. Restore key -> F8 starts summary; second F8 while in-flight is ignored.
    avail.set(true);
    taker.push_summary_ok(vec![], "## Overview\nFirst summary.", Usage::default());
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.pending_count(), 1);
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.pending_count(), 1, "in-flight F8 must be ignored");

    // Verify 100ms delta throttling via direct SummaryDelta inputs.
    let active_id = notes_views(&ui).last().unwrap().id.clone().unwrap();
    ui.clear();
    driver.send(PipelineInput::SummaryDelta {
        job_id: 1,
        note_id: active_id.clone(),
        text: "A".to_string(),
    });
    clock.advance_ms(30);
    driver.send(PipelineInput::SummaryDelta {
        job_id: 1,
        note_id: active_id.clone(),
        text: "AB".to_string(),
    });
    clock.advance_ms(70); // 100ms elapsed since first delta
    driver.tick();
    let gen_texts: Vec<String> = notes_views(&ui)
        .into_iter()
        .filter_map(|v| match v.summary {
            SummaryState::Generating { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(gen_texts, vec!["A", "AB"]);

    // Run queued summary job -> Done + Started + Summary.
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();
    assert!(matches!(
        notes_views(&ui).last().unwrap().summary,
        SummaryState::Done { ref markdown, .. } if markdown == "## Overview\nFirst summary."
    ));

    // 4. Press F8 again -> creates a second summary and appends another NoteEvent::Summary.
    taker.push_summary_ok(vec![], "## Overview\nSecond summary.", Usage::default());
    driver.send_command(UiCommand::RequestSummary);
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();

    let events = sink.events();
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0], NoteEvent::Started { .. }));
    assert!(matches!(
        &events[1],
        NoteEvent::Summary { markdown, .. } if markdown == "## Overview\nFirst summary."
    ));
    assert!(matches!(
        &events[2],
        NoteEvent::Summary { markdown, .. } if markdown == "## Overview\nSecond summary."
    ));
}

#[test]
fn nt3_clear_live_auto_summary_boundary_already_summarized_and_late_results() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings,
        Arc::new(ToggleAvailability::new(true)),
    );
    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // 1. 19 lines (< 20): ClearLive does NOT auto-summarize and emits no NoteEvents (no keynotes/summary).
    for i in 1..=19 {
        driver.send_caption(closed_ev(i, &format!("Line {i}."), clock.now()));
    }
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(20),
    });
    assert!(!spawner.run_next_of(WorkerKind::Notes));
    assert!(sink.events().is_empty());
    assert_eq!(notes_views(&ui).last().unwrap(), &NotesView::default());

    // 2. 20 lines without summary: ClearLive triggers auto-summary, immediately clears UI view,
    //    then emits Started -> Summary -> Ended and N-C4 notice without altering current UI view.
    clock.advance_ms(60_000);
    for i in 20..=39 {
        driver.send_caption(closed_ev(i, &format!("Segment two line {i}."), clock.now()));
    }
    let ended_title = notes_views(&ui).last().unwrap().title.clone();
    taker.push_summary_ok(vec![], "## Overview\nAuto summary.", Usage::default());

    ui.clear();
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(40),
    });
    assert_eq!(notes_views(&ui).last().unwrap(), &NotesView::default());

    // Start a brand-new segment while auto-summary is still running!
    clock.advance_ms(2_000);
    driver.send_caption(closed_ev(40, "Fresh segment line.", clock.now()));
    let new_view_before = notes_views(&ui).last().unwrap().clone();
    assert_eq!(new_view_before.lines, 1);

    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();

    // Auto-summary emitted Started -> Summary -> Ended + N-C4 notice, and did NOT overwrite new segment's UI!
    let events = sink.events();
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0], NoteEvent::Started { .. }));
    assert!(matches!(events[1], NoteEvent::Summary { .. }));
    assert!(matches!(events[2], NoteEvent::Ended { .. }));
    assert!(ui
        .notices()
        .contains(&format_summary_saved_notice(&ended_title)));
    assert_eq!(notes_views(&ui).last().unwrap(), &new_view_before);

    // 3. 20 lines with failed auto-summary and no keynotes: emits zero NoteEvents (3.1).
    let prev_event_count = sink.events().len();
    for i in 41..=59 {
        driver.send_caption(closed_ev(
            i,
            &format!("Third segment line {i}."),
            clock.now(),
        ));
    }
    taker.push_summary_err(LlmError::Timeout);
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(60),
    });
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();
    assert_eq!(
        sink.events().len(),
        prev_event_count,
        "failed auto-summary without prior keynotes must not emit Started or Ended"
    );

    // 4. 20 lines with existing F8 summary: ClearLive does NOT auto-summarize again; emits Ended immediately.
    for i in 60..=79 {
        driver.send_caption(closed_ev(
            i,
            &format!("Fourth segment line {i}."),
            clock.now(),
        ));
    }
    taker.push_summary_ok(vec![], "## Overview\nManual summary.", Usage::default());
    driver.send_command(UiCommand::RequestSummary);
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();

    let count_before_clear = sink.events().len();
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(80),
    });
    assert!(
        !spawner.run_next_of(WorkerKind::Notes),
        "already summarized note must not auto-summarize on ClearLive"
    );
    let events_after = sink.events();
    assert_eq!(events_after.len(), count_before_clear + 1);
    assert!(matches!(events_after.last(), Some(NoteEvent::Ended { .. })));
}

#[test]
fn nt3_late_keynote_for_ended_note_emits_events_without_changing_ui_and_shutdown_cancels() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });

    let deps = make_deps(
        Config {
            partial_translation: false,
            notes_interval_s: 30,
            ..Config::default()
        },
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings,
        Arc::new(ToggleAvailability::new(true)),
    );
    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Queue a keynote call for Note 1, then ClearLive before it completes.
    for i in 1..=5 {
        driver.send_caption(closed_ev(i, &format!("Note 1 line {i}."), clock.now()));
    }
    while spawner.run_next_of(WorkerKind::TranslateClosed) {
        driver.drain_inbox();
    }
    clock.advance_ms(30_000);
    driver.tick();
    assert_eq!(spawner.pending_count(), 1);

    taker.push_keynotes_ok(vec!["Late keynote for note 1"], Usage::default());
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(6),
    });
    // Start Note 2.
    clock.advance_ms(2_000);
    driver.send_caption(closed_ev(6, "Note 2 line 1.", clock.now()));
    while spawner.run_next_of(WorkerKind::TranslateClosed) {
        driver.drain_inbox();
    }
    let note2_view = notes_views(&ui).last().unwrap().clone();
    assert!(note2_view.keynotes.is_empty());

    // Complete Note 1's late keynote -> sends Started, Keynotes, Ended for Note 1; Note 2 UI unchanged!
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();
    assert_eq!(notes_views(&ui).last().unwrap(), &note2_view);
    let events = sink.events();
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0], NoteEvent::Started { .. }));
    assert!(matches!(events[1], NoteEvent::Keynotes { .. }));
    assert!(matches!(events[2], NoteEvent::Ended { .. }));

    // Now start an in-flight summary on Note 2 and shut down -> cancels token, emits no auto-summary.
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.pending_count(), 1);
    driver.shutdown();
    // Running the queued task sees Cancelled and does not emit Summary.
    assert!(spawner.run_next_of(WorkerKind::Notes));
    driver.drain_inbox();
    assert_eq!(sink.events().len(), 3);
}

#[test]
fn nt3_and_nt4_cost_meter_records_notes_usage_and_300k_truncation_works() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let taker = Arc::new(ScriptedNoteTaker::new());
    let sink = Arc::new(RecordingNoteSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });

    let mut cfg = Config {
        partial_translation: false,
        notes_interval_s: 30,
        // Set a tiny max_hourly_usd to confirm notes are NOT paused by the budget guard (3.2).
        max_hourly_usd: Some(0.000_001),
        ..Config::default()
    };
    cfg.prices.insert(
        "gpt-6-luna".to_string(),
        Price {
            input: 0.10,
            cached_input: 0.01,
            output: 0.50,
        },
    );

    let deps = make_deps(
        cfg,
        clock.clone(),
        ui.clone(),
        taker.clone(),
        sink.clone(),
        settings.clone(),
        Arc::new(ToggleAvailability::new(true)),
    );
    let switch = TranslationSwitch::new(false);
    let mut driver = PipelineDriver::new_gated(deps, Arc::new(InlineSpawner), switch.clone());

    // Push > 300,000 chars of closed sentences (also exceeding DEFAULT_MAX_RETAINED_SENTENCES = 256).
    let long_sentence = "w".repeat(1_000);
    for i in 1..=310u64 {
        driver.send_caption(closed_ev(i, &long_sentence, clock.now()));
    }

    // Request summary -> verifies > 256 lines kept, oldest dropped to <= 300,000 chars, truncated = true.
    taker.push_summary_ok(
        vec![],
        "## Overview\nTruncated summary.",
        Usage {
            model: "gpt-6-luna".to_string(),
            input_tokens: 1_000_000,
            cached_input_tokens: 0,
            output_tokens: 1_000_000,
        },
    );
    driver.send_command(UiCommand::RequestSummary);

    let sum_reqs = taker.summary_requests();
    assert_eq!(sum_reqs.len(), 1);
    assert!(
        sum_reqs[0].truncated,
        "expected truncated=true over 300k chars"
    );
    let total_chars: usize = sum_reqs[0]
        .lines
        .iter()
        .map(|l| l.text.chars().count())
        .sum();
    assert!(total_chars <= NOTES_MAX_TRANSCRIPT_CHARS);
    assert!(total_chars >= 299_000);

    // CostMeter recorded $0.10 + $0.50 = $0.60, with translate_calls unchanged (notes != translate).
    clock.advance_ms(1_000);
    driver.tick();
    let snap = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("StatsSnapshot emitted");
    assert!(
        (snap.session_usd - 0.60).abs() < 1e-6,
        "got {}",
        snap.session_usd
    );
    assert_eq!(snap.input_tokens, 1_000_000);
    assert_eq!(snap.output_tokens, 1_000_000);
    assert_eq!(snap.translate_calls, 0);

    // Even with hourly spend way over max_hourly_usd, enabling live notes still dispatches keynotes (3.2).
    settings.set_enabled(true);
    switch.set(true);
    taker.push_keynotes_ok(
        vec!["Keynote despite hourly budget"],
        Usage {
            model: "gpt-6-luna".to_string(),
            input_tokens: 1_000_000,
            cached_input_tokens: 0,
            output_tokens: 0,
        },
    );
    clock.advance_ms(30_000);
    driver.tick();
    assert_eq!(taker.keynote_requests().len(), 1);

    // Shutdown emits NoteEvent::Ended since Started was emitted (N-E6).
    driver.shutdown();
    let events = sink.events();
    assert_eq!(events.len(), 4);
    assert!(matches!(events[0], NoteEvent::Started { .. }));
    assert!(matches!(events[1], NoteEvent::Summary { .. }));
    assert!(matches!(events[2], NoteEvent::Keynotes { .. }));
    assert!(matches!(events[3], NoteEvent::Ended { .. }));
}

#[test]
fn nt3_notes_lane_does_not_block_translation_on_thread_spawner() {
    struct BlockingNoteTaker {
        entered: Arc<Barrier>,
        release: Arc<Barrier>,
    }

    impl NoteTaker for BlockingNoteTaker {
        fn keynotes(
            &self,
            _req: &KeynoteRequest,
            _cancel: &CancelToken,
        ) -> Result<KeynoteOutput, LlmError> {
            Ok(KeynoteOutput {
                items: Vec::new(),
                usage: Usage::default(),
            })
        }

        fn summarize(
            &self,
            _req: &SummaryRequest,
            _on_delta: &mut dyn FnMut(&str),
            _cancel: &CancelToken,
        ) -> Result<SummaryOutput, LlmError> {
            self.entered.wait();
            self.release.wait();
            Ok(SummaryOutput {
                markdown: "## Overview\nDone.".to_string(),
                usage: Usage::default(),
            })
        }

        fn brief(&self, _req: &rtt_core::BriefRequest) -> Result<rtt_core::BriefOutput, LlmError> {
            Err(LlmError::MissingKey)
        }
    }

    let base = Timestamp::from_millis(1_795_700_000_000);
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let note_taker = Arc::new(BlockingNoteTaker {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = PipelineDeps {
        config: Config {
            partial_translation: false,
            ..Config::default()
        },
        store: None,
        translator: translator.clone(),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui: ui.clone(),
        clock: Arc::new(ManualClock::new(base)),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(ToggleAvailability::new(true)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker,
        note_sink: Arc::new(RecordingNoteSink::new()),
        notes: SharedNotesSettings::new(NotesSettings {
            enabled: false,
            auto_summary: false,
            export: NotesExport::Off,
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
    };

    let handle = spawn_pipeline(deps).expect("spawn pipeline");
    handle.send_caption(closed_ev(1, "First sentence.", base));
    handle.send_command(UiCommand::RequestSummary);

    // Wait until WorkerKind::Notes is blocked inside summarize().
    entered.wait();

    // Send a second closed sentence and confirm translation finishes while notes is blocked!
    handle.send_caption(closed_ev(2, "Second sentence.", base.add_ms(1_000)));
    let deadline = Instant::now() + Duration::from_secs(3);
    while translator.call_count() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(translator.call_count(), 2);

    release.wait();
    handle.join();
}

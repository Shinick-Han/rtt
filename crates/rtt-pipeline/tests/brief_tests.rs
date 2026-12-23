//! Offline tests for pipeline meeting brief generation (`review-plan` RT-2, 4.4, 5.2 R-E1).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    ActionItem, BriefOutput, BriefRequest, CancelToken, CaptionEvent, Config, FixedAvailability,
    FixedLanguages, KeynoteOutput, KeynoteRequest, Lang, LanguageSettings, LlmError, NoteEvent,
    NoteSink, NoteTaker, NotesExport, NotesSettings, NotesView, Phase, ReviewState, SentenceId,
    SentenceUpdate, SharedNotesSettings, StopToken, SummaryOutput, SummaryRequest, Timestamp,
    UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, WorkerKind, WorkerSpawner,
};
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00 offset")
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

#[derive(Default)]
struct RecordingNoteSink {
    events: Mutex<Vec<NoteEvent>>,
}

impl RecordingNoteSink {
    fn new() -> Self {
        Self::default()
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

#[derive(Default)]
struct ScriptedBriefNoteTaker {
    summary_responses: Mutex<VecDeque<Result<SummaryOutput, LlmError>>>,
    brief_responses: Mutex<VecDeque<Result<BriefOutput, LlmError>>>,
    brief_requests: Mutex<Vec<BriefRequest>>,
    in_flight_briefs: AtomicUsize,
    max_concurrent_briefs: AtomicUsize,
}

impl ScriptedBriefNoteTaker {
    fn new() -> Self {
        Self::default()
    }

    fn push_summary_ok(&self, markdown: impl Into<String>) {
        self.summary_responses
            .lock()
            .unwrap()
            .push_back(Ok(SummaryOutput {
                markdown: markdown.into(),
                usage: Usage {
                    model: "gpt-5.4-mini".to_string(),
                    input_tokens: 100,
                    cached_input_tokens: 0,
                    output_tokens: 40,
                },
            }));
    }

    fn push_brief(&self, res: Result<BriefOutput, LlmError>) {
        self.brief_responses.lock().unwrap().push_back(res);
    }

    fn brief_requests(&self) -> Vec<BriefRequest> {
        self.brief_requests.lock().unwrap().clone()
    }

    fn max_concurrent_briefs(&self) -> usize {
        self.max_concurrent_briefs.load(Ordering::SeqCst)
    }
}

impl NoteTaker for ScriptedBriefNoteTaker {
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
        self.summary_responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                Ok(SummaryOutput {
                    markdown: "## Overview\nAgreed on schedule.".to_string(),
                    usage: Usage::default(),
                })
            })
    }

    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        let active = self.in_flight_briefs.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_concurrent_briefs
            .fetch_max(active, Ordering::SeqCst);
        self.brief_requests.lock().unwrap().push(req.clone());
        let res = self
            .brief_responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                Ok(BriefOutput {
                    decisions: vec!["Ship on Monday".to_string()],
                    actions: vec![ActionItem {
                        task: "Update changelog".to_string(),
                        owner: Some("Alex".to_string()),
                        due: None,
                    }],
                    questions: Vec::new(),
                })
            });
        self.in_flight_briefs.fetch_sub(1, Ordering::SeqCst);
        res
    }
}

fn notes_views(ui: &RecordingUiSink) -> Vec<NotesView> {
    ui.updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Notes(view) => Some(view),
            _ => None,
        })
        .collect()
}

fn build_deps(
    base: Timestamp,
    note_taker: Arc<dyn NoteTaker>,
    note_sink: Arc<dyn NoteSink>,
    settings: SharedNotesSettings,
    translator: Arc<FakeTranslator>,
    ui: Arc<RecordingUiSink>,
) -> PipelineDeps {
    PipelineDeps {
        config: Config {
            partial_translation: false,
            notes_enabled: false,
            ..Config::default()
        },
        store: None,
        translator,
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui,
        clock: Arc::new(ManualClock::new(base)),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker,
        note_sink,
        notes: settings,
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
fn rt2_summary_done_runs_brief_once_and_handles_non_empty_empty_and_failed() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let note_taker = Arc::new(ScriptedBriefNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("월요일에 v0.7을 출시하자.");
    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: true,
    });

    // 1. Non-empty brief emits Drafting -> NoteEvent::Brief once with source + translation input.
    note_taker.push_summary_ok("## Overview\nShip v0.7 on Monday.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: vec!["Ship v0.7 on Monday".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    }));

    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new(
        build_deps(
            base,
            note_taker.clone(),
            note_sink.clone(),
            settings.clone(),
            translator,
            ui.clone(),
        ),
        spawner.clone(),
    );

    driver.send_caption(closed_ev(1, "Let us ship v0.7 on Monday.", base));
    // Finish closed translation so source + translation are both recorded for brief input (R-2).
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();

    driver.send_command(UiCommand::RequestSummary);
    // Run only the summary task first.
    assert!(spawner.run_next());
    driver.drain_inbox();

    // Immediately after summary Done, review state is Drafting and brief task is queued.
    let latest = notes_views(&ui).pop().expect("notes view");
    assert_eq!(latest.review, ReviewState::Drafting);
    assert_eq!(note_taker.brief_requests().len(), 0);

    // Now run the queued brief task.
    assert!(spawner.run_next());
    driver.drain_inbox();

    let reqs = note_taker.brief_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        reqs[0].summary_markdown,
        "## Overview\nShip v0.7 on Monday."
    );
    assert_eq!(reqs[0].target, Lang::Ko);
    assert_eq!(reqs[0].lines.len(), 1);
    assert!(reqs[0].lines[0]
        .text
        .contains("Let us ship v0.7 on Monday."));
    assert!(reqs[0].lines[0].text.contains("월요일에 v0.7을 출시하자."));

    let brief_events: Vec<_> = note_sink
        .events()
        .into_iter()
        .filter(|e| matches!(e, NoteEvent::Brief { .. }))
        .collect();
    assert_eq!(brief_events.len(), 1);

    // 2. Empty brief (questions only, R-4) -> ReviewState::Empty and NO NoteEvent::Brief.
    note_taker.push_summary_ok("## Overview\nOnly open questions.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: Vec::new(),
        actions: Vec::new(),
        questions: vec!["What is the budget?".to_string()],
    }));
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();

    let latest_empty = notes_views(&ui).pop().expect("notes view");
    assert_eq!(latest_empty.review, ReviewState::Empty);
    let brief_count_after_empty = note_sink
        .events()
        .into_iter()
        .filter(|e| matches!(e, NoteEvent::Brief { .. }))
        .count();
    assert_eq!(brief_count_after_empty, 1);

    // 3. Failed brief -> ReviewState::Failed and NO NoteEvent::Brief.
    note_taker.push_summary_ok("## Overview\nRetry test.");
    note_taker.push_brief(Err(LlmError::BadResponse("invalid JSON".to_string())));
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();

    let latest_failed = notes_views(&ui).pop().expect("notes view");
    assert!(matches!(latest_failed.review, ReviewState::Failed { .. }));
    let brief_count_after_fail = note_sink
        .events()
        .into_iter()
        .filter(|e| matches!(e, NoteEvent::Brief { .. }))
        .count();
    assert_eq!(brief_count_after_fail, 1);
}

#[test]
fn rt2_review_off_skips_brief_generation() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let note_taker = Arc::new(ScriptedBriefNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });

    let mut driver = PipelineDriver::new(
        build_deps(
            base,
            note_taker.clone(),
            note_sink.clone(),
            settings,
            translator,
            ui.clone(),
        ),
        Arc::new(InlineSpawner),
    );

    driver.send_caption(closed_ev(1, "We decided to defer the migration.", base));
    driver.send_command(UiCommand::RequestSummary);

    assert_eq!(note_taker.brief_requests().len(), 0);
    let latest = notes_views(&ui).pop().expect("notes view");
    assert_eq!(latest.review, ReviewState::Idle);
    assert!(note_sink
        .events()
        .iter()
        .all(|e| !matches!(e, NoteEvent::Brief { .. })));
    assert!(note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::Summary { .. })));
}

#[test]
fn rt2_clear_live_delivers_brief_under_previous_note_id_for_in_flight_and_auto_summary() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let note_taker = Arc::new(ScriptedBriefNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: true,
        export: NotesExport::Off,
        review: true,
    });

    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new(
        build_deps(
            base,
            note_taker.clone(),
            note_sink.clone(),
            settings,
            translator,
            ui.clone(),
        ),
        spawner.clone(),
    );

    // Subcase A: F8 summary finishes -> brief is in flight -> ClearLive happens ->
    // brief still emits NoteEvent::Brief under old note_id BEFORE NoteEvent::Ended.
    driver.send_caption(closed_ev(1, "Old note decision made.", base));
    let _ = spawner.run_all();
    driver.drain_inbox();

    let old_note_id = notes_views(&ui)
        .into_iter()
        .rev()
        .find_map(|v| v.id)
        .expect("old note id");

    note_taker.push_summary_ok("## Overview\nOld note summary.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: vec!["Old note decision".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    }));
    driver.send_command(UiCommand::RequestSummary);
    // Run summary -> queues brief.
    assert!(spawner.run_next());
    driver.drain_inbox();

    // ClearLive while brief is still queued / in flight!
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });
    assert_eq!(notes_views(&ui).pop().unwrap().id, None);
    assert_eq!(notes_views(&ui).pop().unwrap().review, ReviewState::Idle);

    // Start a brand-new note in the cleared segment.
    let new_at = base.add_ms(60_000);
    driver.send_caption(closed_ev(2, "New segment starts here.", new_at));

    // Now run the old brief task (and any translation task).
    while spawner.run_next() {
        driver.drain_inbox();
    }

    let events = note_sink.events();
    let brief_pos = events
        .iter()
        .position(|e| matches!(e, NoteEvent::Brief { id, .. } if *id == old_note_id))
        .expect("old note brief event must be emitted");
    let ended_pos = events
        .iter()
        .position(|e| matches!(e, NoteEvent::Ended { id } if *id == old_note_id))
        .expect("old note ended event must be emitted");
    assert!(
        brief_pos < ended_pos,
        "NoteEvent::Brief must arrive before NoteEvent::Ended"
    );

    // Active new note's review state remains Idle (unaffected by old note brief).
    let active_view = notes_views(&ui).pop().expect("active view");
    assert_ne!(active_view.id.as_ref(), Some(&old_note_id));
    assert_eq!(active_view.review, ReviewState::Idle);

    // Subcase B: Auto-summary triggered by ClearLive (>= 20 lines) also triggers brief for that ended note (R-1).
    for i in 3..=22u64 {
        driver.send_caption(closed_ev(
            i,
            &format!("Auto summary sentence number {i}."),
            new_at.add_ms((i as i64) * 1_000),
        ));
    }
    while spawner.run_next() {
        driver.drain_inbox();
    }

    let second_note_id = notes_views(&ui)
        .into_iter()
        .rev()
        .find_map(|v| v.id)
        .expect("second note id");

    note_taker.push_summary_ok("## Overview\nAuto summary body.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: vec!["Auto-summary decision".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    }));

    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(23),
    });
    while spawner.run_next() {
        driver.drain_inbox();
    }

    let events_after_auto = note_sink.events();
    let auto_brief_pos = events_after_auto
        .iter()
        .position(|e| matches!(e, NoteEvent::Brief { id, .. } if *id == second_note_id))
        .expect("auto-summary must trigger NoteEvent::Brief under ended note id");
    let auto_ended_pos = events_after_auto
        .iter()
        .position(|e| matches!(e, NoteEvent::Ended { id } if *id == second_note_id))
        .expect("ended event after auto-summary brief");
    assert!(auto_brief_pos < auto_ended_pos);
}

type SpawnedTask = (WorkerKind, Box<dyn FnOnce() + Send + 'static>);

#[derive(Default)]
struct SelectiveSpawner {
    tasks: Mutex<Vec<SpawnedTask>>,
}

impl SelectiveSpawner {
    fn new() -> Self {
        Self::default()
    }

    fn pending_count(&self) -> usize {
        self.tasks.lock().unwrap().len()
    }

    fn run_at(&self, idx: usize) {
        let (_kind, task) = self.tasks.lock().unwrap().remove(idx);
        task();
    }
}

impl WorkerSpawner for SelectiveSpawner {
    fn spawn(&self, kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>) {
        self.tasks.lock().unwrap().push((kind, task));
    }
}

#[test]
fn rt2_overlapping_summary_supersedes_in_flight_brief_without_running_two_concurrently() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let note_taker = Arc::new(ScriptedBriefNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: true,
    });

    let spawner = Arc::new(SelectiveSpawner::new());
    let mut driver = PipelineDriver::new(
        build_deps(
            base,
            note_taker.clone(),
            note_sink.clone(),
            settings,
            translator,
            ui.clone(),
        ),
        spawner.clone(),
    );

    driver.send_caption(closed_ev(1, "First proposal discussed.", base));
    // Run closed translation task.
    spawner.run_at(0);
    driver.drain_inbox();

    // Summary #1 completes -> queues Brief #1 (still in flight).
    note_taker.push_summary_ok("## Overview\nSummary v1.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: vec!["Stale decision from v1".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    }));
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(spawner.pending_count(), 1);
    spawner.run_at(0); // Summary #1
    driver.drain_inbox();
    assert_eq!(spawner.pending_count(), 1, "Brief #1 should be in flight");

    // While Brief #1 is still in flight, user triggers Summary #2 (F8).
    note_taker.push_summary_ok("## Overview\nSummary v2.");
    note_taker.push_brief(Ok(BriefOutput {
        decisions: vec!["Fresh decision from v2".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    }));
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(
        spawner.pending_count(),
        2,
        "spawner holds [Brief #1, Summary #2]"
    );

    // Run Summary #2 BEFORE Brief #1 completes.
    spawner.run_at(1);
    driver.drain_inbox();

    // R-E1: Brief #2 must NOT be dispatched concurrently while Brief #1 is still in flight.
    assert_eq!(
        spawner.pending_count(),
        1,
        "only Brief #1 may be in flight; Brief #2 waits until Brief #1 completes"
    );
    assert_eq!(note_taker.brief_requests().len(), 0);

    // Now Brief #1 finishes -> its stale result must be discarded and Brief #2 dispatched.
    spawner.run_at(0);
    driver.drain_inbox();
    assert!(
        note_sink
            .events()
            .iter()
            .all(|e| !matches!(e, NoteEvent::Brief { .. })),
        "superseded Brief #1 result must be discarded"
    );
    assert_eq!(
        spawner.pending_count(),
        1,
        "Brief #2 should now be dispatched after Brief #1 finished"
    );

    // Now Brief #2 finishes -> fresh result emitted.
    spawner.run_at(0);
    driver.drain_inbox();
    assert_eq!(spawner.pending_count(), 0);

    let brief_events: Vec<BriefOutput> = note_sink
        .events()
        .into_iter()
        .filter_map(|e| match e {
            NoteEvent::Brief { brief, .. } => Some(brief),
            _ => None,
        })
        .collect();
    assert_eq!(brief_events.len(), 1);
    assert_eq!(brief_events[0].decisions, vec!["Fresh decision from v2"]);

    let reqs = note_taker.brief_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].summary_markdown, "## Overview\nSummary v1.");
    assert_eq!(reqs[1].summary_markdown, "## Overview\nSummary v2.");
    assert_eq!(note_taker.max_concurrent_briefs(), 1);
    assert_eq!(
        notes_views(&ui).pop().unwrap().review,
        ReviewState::Drafting
    );
}

#[test]
fn rt2_brief_request_respects_max_transcript_chars_limit() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let note_taker = Arc::new(ScriptedBriefNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: true,
    });

    let chunk = "a".repeat(2_000);
    let tr_chunk = "b".repeat(2_000);
    for _ in 0..30 {
        translator.push_ok(&tr_chunk);
    }

    let mut driver = PipelineDriver::new(
        build_deps(
            base,
            note_taker.clone(),
            note_sink,
            settings,
            translator,
            ui,
        ),
        Arc::new(InlineSpawner),
    );

    for i in 1..=30u64 {
        driver.send_caption(closed_ev(i, &chunk, base.add_ms((i as i64) * 1_000)));
    }
    driver.send_command(UiCommand::RequestSummary);

    let reqs = note_taker.brief_requests();
    assert_eq!(reqs.len(), 1);
    let total_chars: usize = reqs[0].lines.iter().map(|l| l.text.chars().count()).sum();
    assert!(
        total_chars <= rtt_core::NOTES_MAX_TRANSCRIPT_CHARS,
        "brief transcript chars ({total_chars}) exceeded NOTES_MAX_TRANSCRIPT_CHARS ({})",
        rtt_core::NOTES_MAX_TRANSCRIPT_CHARS
    );
    assert!(!reqs[0].lines.is_empty());
}

//! W1 annot engine tests (`docs/annot-plan.md` A-1, A-2, A-3, A-6, D-4, D-6, H-1).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    Annotation, BriefOutput, BriefRequest, CancelToken, CaptionEvent, Config, FixedAvailability,
    FixedLanguages, Keynote, KeynoteKind, KeynoteOutput, KeynoteRequest, LanguageSettings,
    LlmError, NoteEvent, NoteId, NoteSink, NoteTaker, NotesExport, NotesSettings, NotesView,
    NullNoteSink, NullNoteTaker, Phase, ReviewState, SentenceId, SentenceUpdate,
    SharedNotesSettings, StopToken, SummaryOutput, SummaryRequest, SummaryState, Timestamp,
    UiCommand, UiUpdate, Usage,
};
use rtt_notes::{save_note, NoteRecord, REVIEWS_FILE_NAME};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineAction, PipelineDeps, PipelineDriver, PipelineEngine,
    PipelineInput, DEFAULT_HISTORY_LOAD_LIMIT, KEYNOTE_EXISTING_LIMIT, MEMO_MAX_CHARS,
    PIN_MAX_CHARS,
};
use rtt_store::{parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-annot-{prefix}-{}-{seq}",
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

#[derive(Default)]
struct RecordingNoteSink {
    events: Mutex<Vec<NoteEvent>>,
}

impl RecordingNoteSink {
    fn events(&self) -> Vec<NoteEvent> {
        self.events.lock().expect("lock").clone()
    }
}

impl NoteSink for RecordingNoteSink {
    fn send(&self, event: NoteEvent) {
        self.events.lock().expect("lock").push(event);
    }
}

#[derive(Default)]
struct CapturingNoteTaker {
    keynote_requests: Mutex<Vec<KeynoteRequest>>,
    keynote_reply: Mutex<Vec<String>>,
    summary_markdown: Mutex<String>,
}

impl CapturingNoteTaker {
    fn with_replies(keynotes: Vec<String>, summary: &str) -> Self {
        Self {
            keynote_requests: Mutex::new(Vec::new()),
            keynote_reply: Mutex::new(keynotes),
            summary_markdown: Mutex::new(summary.to_string()),
        }
    }

    fn requests(&self) -> Vec<KeynoteRequest> {
        self.keynote_requests.lock().expect("lock").clone()
    }
}

impl NoteTaker for CapturingNoteTaker {
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        _cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        self.keynote_requests
            .lock()
            .expect("lock")
            .push(req.clone());
        let items = self.keynote_reply.lock().expect("lock").clone();
        Ok(KeynoteOutput {
            items,
            usage: Usage::default(),
        })
    }

    fn summarize(
        &self,
        _req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        _cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        let md = self.summary_markdown.lock().expect("lock").clone();
        on_delta(&md);
        Ok(SummaryOutput {
            markdown: md,
            usage: Usage::default(),
        })
    }

    fn brief(&self, _req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        Ok(BriefOutput::default())
    }
}

fn in_memory_deps(
    config: Config,
    clock: Arc<ManualClock>,
    ui: Arc<RecordingUiSink>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store: None,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui,
        clock,
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: DEFAULT_HISTORY_LOAD_LIMIT,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: Arc::new(NullNoteTaker),
        note_sink: Arc::new(NullNoteSink),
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
    }
}

fn closed_sentence(id: u64, text: &str, at: Timestamp) -> CaptionEvent {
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

fn last_notes_view(ui: &RecordingUiSink) -> NotesView {
    ui.updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Notes(v) => Some(v),
            _ => None,
        })
        .expect("expected UiUpdate::Notes")
}

fn all_annotations_updates(ui: &RecordingUiSink) -> Vec<Vec<Annotation>> {
    ui.updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Annotations(items) => Some(items),
            _ => None,
        })
        .collect()
}

fn seed_previous_note(dir: &Path, started_at: Timestamp) -> NoteRecord {
    let mut rec = NoteRecord::new(
        NoteId("20261129-140000".to_string()),
        "RTT 2026-11-29 14:00".to_string(),
        started_at,
        NotesExport::Off,
    );
    rec.push_keynotes(vec![
        Keynote {
            at: started_at.add_ms(60_000),
            text: "Previous auto point".to_string(),
            kind: KeynoteKind::Auto,
        },
        Keynote {
            at: started_at.add_ms(90_000),
            text: "Previous memo item".to_string(),
            kind: KeynoteKind::Memo,
        },
    ]);
    rec.push_summary(
        started_at.add_ms(120_000),
        "## Overview\nPrevious note summary.".to_string(),
    );
    rec.ended = true;
    save_note(dir, &rec, kst()).expect("save previous note");
    rec
}

#[test]
fn a1_a2_a3_memo_and_pin_start_note_when_none_and_sanitize_caps() {
    let start = ts_kst(2026, 11, 29, 14, 36, 0);
    let clock = Arc::new(ManualClock::new(start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());

    let mut engine = PipelineEngine::new(
        Config::default(),
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_note_sink(note_sink.clone())
    .with_notes_settings(SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    }));
    engine.start();

    // Blank memo/pin are ignored and do not start a note.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at: start,
        text: "   \r\n\t  ".to_string(),
    }));
    let _ = engine.handle(PipelineInput::Ui(UiCommand::PinKeynote {
        at: start,
        text: "   ".to_string(),
    }));
    assert!(note_sink.events().is_empty());

    // AddMemo starts a new note, flattens newlines, and caps at MEMO_MAX_CHARS (500).
    let long_memo = format!("  line one\nline two {}  ", "a".repeat(600));
    let memo_at = ts_kst(2026, 11, 29, 14, 35, 10);
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at: memo_at,
        text: long_memo,
    }));

    let view = last_notes_view(&ui);
    let expected_id = NoteId("20261129-143600".to_string());
    assert_eq!(view.id.as_ref(), Some(&expected_id));
    assert_eq!(view.title, "RTT 2026-11-29 14:36");
    assert_eq!(view.keynotes.len(), 1);
    assert_eq!(view.keynotes[0].at, memo_at);
    assert_eq!(view.keynotes[0].kind, KeynoteKind::Memo);
    assert!(!view.keynotes[0].text.contains('\n'));
    assert!(view.keynotes[0].text.starts_with("line one line two "));
    assert_eq!(view.keynotes[0].text.chars().count(), MEMO_MAX_CHARS);

    // PinKeynote appends to the same note (no duplicate Started), normalizes whitespace, caps at 300.
    let long_pin = format!("  Decision:   ship\tnow  {}  ", "b".repeat(400));
    let pin_at = ts_kst(2026, 11, 29, 14, 36, 5);
    let _ = engine.handle(PipelineInput::Ui(UiCommand::PinKeynote {
        at: pin_at,
        text: long_pin,
    }));

    let view2 = last_notes_view(&ui);
    assert_eq!(view2.id.as_ref(), Some(&expected_id));
    assert_eq!(view2.keynotes.len(), 2);
    assert_eq!(view2.keynotes[1].at, pin_at);
    assert_eq!(view2.keynotes[1].kind, KeynoteKind::Pinned);
    assert!(view2.keynotes[1].text.starts_with("Decision: ship now "));
    assert_eq!(view2.keynotes[1].text.chars().count(), PIN_MAX_CHARS);

    let events = note_sink.events();
    assert_eq!(events.len(), 3);
    assert!(matches!(
        &events[0],
        NoteEvent::Started { id, title, started_at }
            if id == &expected_id && title == "RTT 2026-11-29 14:36" && *started_at == start
    ));
    assert!(matches!(
        &events[1],
        NoteEvent::Keynotes { id, items }
            if id == &expected_id && items.len() == 1 && items[0].kind == KeynoteKind::Memo
    ));
    assert!(matches!(
        &events[2],
        NoteEvent::Keynotes { id, items }
            if id == &expected_id && items.len() == 1 && items[0].kind == KeynoteKind::Pinned
    ));

    engine.shutdown();
    assert!(note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::Ended { id } if id == &expected_id)));
}

#[test]
fn a3_memo_and_pin_start_note_when_live_notes_off_without_auto_keynotes_or_summary() {
    let start = ts_kst(2026, 11, 29, 15, 0, 0);
    let clock = Arc::new(ManualClock::new(start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());

    let mut engine = PipelineEngine::new(
        Config::default(),
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_note_sink(note_sink.clone())
    .with_notes_settings(SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    }));
    engine.start();

    // Feed 40 closed sentences and advance past interval: no auto keynotes should run.
    for i in 1..=40u64 {
        let t = start.add_ms((i as i64) * 1_000);
        clock.set(t);
        let actions = engine.handle(PipelineInput::Caption(closed_sentence(
            i,
            &format!("Sentence {i} about the rollout plan."),
            t,
        )));
        assert!(!actions
            .iter()
            .any(|a| matches!(a, PipelineAction::StartKeynotes { .. })));
    }
    clock.set(start.add_ms(180_000));
    let tick_actions = engine.handle(PipelineInput::Tick);
    assert!(!tick_actions
        .iter()
        .any(|a| matches!(a, PipelineAction::StartKeynotes { .. })));
    assert!(note_sink.events().is_empty());

    // Now add a memo and a pinned keynote even though Live notes is Off.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at: start.add_ms(10_000),
        text: "Personal follow-up".to_string(),
    }));
    let _ = engine.handle(PipelineInput::Ui(UiCommand::PinKeynote {
        at: start.add_ms(20_000),
        text: "Rollout starts Tuesday".to_string(),
    }));

    let view = last_notes_view(&ui);
    assert_eq!(view.keynotes.len(), 2);
    assert_eq!(view.keynotes[0].kind, KeynoteKind::Memo);
    assert_eq!(view.keynotes[1].kind, KeynoteKind::Pinned);

    let events = note_sink.events();
    assert!(events
        .iter()
        .any(|e| matches!(e, NoteEvent::Started { .. })));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, NoteEvent::Keynotes { .. }))
            .count(),
        2
    );

    // ClearLive must emit Ended without launching an auto summary.
    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(41),
    }));
    assert!(!clear_actions
        .iter()
        .any(|a| matches!(a, PipelineAction::StartSummary { .. })));
    assert!(note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::Ended { .. })));
}

#[test]
fn a3_memo_and_pin_while_previous_note_shown_start_new_note_instead_of_resuming() {
    let dir = TempDir::new("prev_note_new");
    let prev_start = ts_kst(2026, 11, 29, 14, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0);
    let prev = seed_previous_note(dir.path(), prev_start);

    let store = DataStore::with_offset(dir.path(), "annot-prev-test", kst());
    let clock = Arc::new(ManualClock::new(run_start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());

    let mut engine = PipelineEngine::new(
        Config {
            notes_enabled: true,
            ..Config::default()
        },
        clock,
        ui.clone(),
        Some(store),
        kst(),
        true,
        Vec::new(),
    )
    .with_note_sink(note_sink.clone())
    .with_notes_settings(SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    }));
    engine.start();

    assert!(ui
        .updates()
        .iter()
        .any(|u| matches!(u, UiUpdate::PreviousNote(v) if v.id.as_ref() == Some(&prev.id))));

    // AddMemo while previous note is displayed -> creates a brand-new note, NOT prev.id.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at: prev_start.add_ms(30_000),
        text: "Memo on an older caption".to_string(),
    }));

    let view = last_notes_view(&ui);
    assert_ne!(view.id.as_ref(), Some(&prev.id));
    assert_eq!(view.id, Some(NoteId("20261129-150000".to_string())));
    assert_eq!(view.keynotes.len(), 1);
    assert_eq!(view.keynotes[0].text, "Memo on an older caption");

    let events = note_sink.events();
    assert!(!events
        .iter()
        .any(|e| matches!(e, NoteEvent::Resumed { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, NoteEvent::Started { id, .. } if id != &prev.id)));

    // Subsequent RequestSummary (F8) must NOT resume the previous note.
    let summary_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    assert!(!summary_actions
        .iter()
        .any(|a| matches!(a, PipelineAction::LoadNoteLines { .. })));
    assert!(!note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::Resumed { .. })));
}

#[test]
fn a6_next_auto_keynotes_passes_pinned_as_existing_and_excludes_memos() {
    let start = ts_kst(2026, 11, 29, 16, 0, 0);
    let clock = Arc::new(ManualClock::new(start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(CapturingNoteTaker::with_replies(
        vec!["Auto point one".to_string()],
        "## Overview\nSummary.",
    ));

    let cfg = Config {
        notes_enabled: true,
        notes_interval_s: 30,
        ..Config::default()
    };
    let deps = in_memory_deps(cfg, clock.clone(), ui.clone())
        .with_note_taker(note_taker.clone())
        .with_notes_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }));

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Batch 1: 5 closed sentences + 30s -> produces 1 Auto keynote.
    for i in 1..=5u64 {
        let t = start.add_ms((i as i64) * 1_000);
        clock.set(t);
        driver.send_caption(closed_sentence(i, &format!("First batch line {i}."), t));
    }
    clock.set(start.add_ms(35_000));
    driver.tick();
    assert_eq!(note_taker.requests().len(), 1);
    assert!(note_taker.requests()[0].existing.is_empty());

    // Add memos and a pinned keynote before batch 2.
    driver.send_command(UiCommand::AddMemo {
        at: start.add_ms(36_000),
        text: "Private reminder: ask Alice".to_string(),
    });
    driver.send_command(UiCommand::PinKeynote {
        at: start.add_ms(37_000),
        text: "Pinned milestone: freeze API Friday".to_string(),
    });
    for m in 0..KEYNOTE_EXISTING_LIMIT {
        driver.send_command(UiCommand::AddMemo {
            at: start.add_ms(38_000 + m as i64),
            text: format!("Extra memo {m}"),
        });
    }

    // Batch 2: 5 more closed sentences + 30s -> triggers second auto keynote request.
    for i in 6..=10u64 {
        let t = start.add_ms(40_000 + (i as i64) * 1_000);
        clock.set(t);
        driver.send_caption(closed_sentence(i, &format!("Second batch line {i}."), t));
    }
    clock.set(start.add_ms(80_000));
    driver.tick();

    let requests = note_taker.requests();
    assert_eq!(requests.len(), 2);
    // Pinned keynote is included alongside Auto; none of the 41 Memos appear or crowd out existing.
    assert_eq!(
        requests[1].existing,
        vec![
            "Auto point one".to_string(),
            "Pinned milestone: freeze API Friday".to_string(),
        ]
    );
}

#[test]
fn d4_d6_remove_and_edit_current_note_updates_view_emits_events_and_preserves_summary() {
    let start = ts_kst(2026, 11, 29, 17, 0, 0);
    let clock = Arc::new(ManualClock::new(start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let note_taker = Arc::new(CapturingNoteTaker::with_replies(
        vec!["Auto keynote".to_string()],
        "## Overview\nCompleted summary body.",
    ));

    let cfg = Config {
        notes_enabled: true,
        notes_interval_s: 30,
        notes_review: true,
        ..Config::default()
    };
    let deps = in_memory_deps(cfg, clock.clone(), ui.clone())
        .with_note_taker(note_taker)
        .with_note_sink(note_sink.clone())
        .with_notes_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: true,
        }));

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Seed 5 closed lines and trigger 1 auto keynote + 1 completed summary + Empty review state.
    for i in 1..=5u64 {
        let t = start.add_ms((i as i64) * 1_000);
        clock.set(t);
        driver.send_caption(closed_sentence(i, &format!("Discussion line {i}."), t));
    }
    clock.set(start.add_ms(35_000));
    driver.tick();
    driver.send_command(UiCommand::RequestSummary);

    let memo_at = start.add_ms(36_000);
    let pin_at = start.add_ms(37_000);
    driver.send_command(UiCommand::AddMemo {
        at: memo_at,
        text: "Original memo".to_string(),
    });
    // Duplicate (at, text) memo to verify RemoveNoteItem deletes only the first match.
    driver.send_command(UiCommand::AddMemo {
        at: memo_at,
        text: "Original memo".to_string(),
    });
    driver.send_command(UiCommand::PinKeynote {
        at: pin_at,
        text: "Original pin".to_string(),
    });

    let before = last_notes_view(&ui);
    let note_id = before.id.clone().expect("active note id");
    assert_eq!(before.keynotes.len(), 4);
    let auto_at = before.keynotes[0].at;
    assert!(matches!(before.summary, SummaryState::Done { .. }));
    assert_eq!(before.review, ReviewState::Empty);

    // D-3: Editing an Auto keynote is ignored.
    driver.send_command(UiCommand::EditNoteItem {
        note: note_id.clone(),
        at: auto_at,
        old_text: "Auto keynote".to_string(),
        new_text: "Should not edit".to_string(),
    });
    assert!(!note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::ItemEdited { .. })));

    // Edit Pinned and Memo items.
    driver.send_command(UiCommand::EditNoteItem {
        note: note_id.clone(),
        at: pin_at,
        old_text: "Original pin".to_string(),
        new_text: "Updated pin".to_string(),
    });
    driver.send_command(UiCommand::EditNoteItem {
        note: note_id.clone(),
        at: memo_at,
        old_text: "Original memo".to_string(),
        new_text: "Updated memo".to_string(),
    });

    let after_edit = last_notes_view(&ui);
    assert_eq!(after_edit.keynotes[0].text, "Auto keynote");
    assert_eq!(after_edit.keynotes[1].text, "Updated memo");
    assert_eq!(after_edit.keynotes[2].text, "Original memo");
    assert_eq!(after_edit.keynotes[3].text, "Updated pin");
    // D-6: Summary and review state remain untouched.
    assert_eq!(after_edit.summary, before.summary);
    assert_eq!(after_edit.review, before.review);

    // Remove Auto keynote + one duplicate memo.
    driver.send_command(UiCommand::RemoveNoteItem {
        note: note_id.clone(),
        at: auto_at,
        text: "Auto keynote".to_string(),
    });
    driver.send_command(UiCommand::RemoveNoteItem {
        note: note_id.clone(),
        at: memo_at,
        text: "Original memo".to_string(),
    });

    let after_remove = last_notes_view(&ui);
    assert_eq!(after_remove.keynotes.len(), 2);
    assert_eq!(after_remove.keynotes[0].text, "Updated memo");
    assert_eq!(after_remove.keynotes[1].text, "Updated pin");
    assert_eq!(after_remove.summary, before.summary);
    assert_eq!(after_remove.review, before.review);

    let events = note_sink.events();
    assert!(events.iter().any(|e| matches!(
        e,
        NoteEvent::ItemEdited { id, at, old_text, new_text }
            if id == &note_id && *at == pin_at && old_text == "Original pin" && new_text == "Updated pin"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        NoteEvent::ItemEdited { id, at, old_text, new_text }
            if id == &note_id && *at == memo_at && old_text == "Original memo" && new_text == "Updated memo"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        NoteEvent::ItemRemoved { id, at, text }
            if id == &note_id && *at == auto_at && text == "Auto keynote"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        NoteEvent::ItemRemoved { id, at, text }
            if id == &note_id && *at == memo_at && text == "Original memo"
    )));
}

#[test]
fn d4_remove_and_edit_previous_note_emits_events_with_previous_id_and_updates_resume_candidate() {
    let dir = TempDir::new("prev_edit_remove");
    let prev_start = ts_kst(2026, 11, 29, 14, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0);
    let prev = seed_previous_note(dir.path(), prev_start);

    let store = DataStore::with_offset(dir.path(), "annot-prev-edit", kst());
    let clock = Arc::new(ManualClock::new(run_start));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());

    let mut engine = PipelineEngine::new(
        Config {
            notes_enabled: true,
            ..Config::default()
        },
        clock,
        ui.clone(),
        Some(store),
        kst(),
        true,
        Vec::new(),
    )
    .with_note_sink(note_sink.clone())
    .with_notes_settings(SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    }));
    engine.start();

    let notes_updates_before = ui
        .updates()
        .iter()
        .filter(|u| matches!(u, UiUpdate::Notes(_)))
        .count();

    let auto_at = prev_start.add_ms(60_000);
    let memo_at = prev_start.add_ms(90_000);

    // Editing an Auto item in the previous note is ignored.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::EditNoteItem {
        note: prev.id.clone(),
        at: auto_at,
        old_text: "Previous auto point".to_string(),
        new_text: "Blocked edit".to_string(),
    }));
    assert!(note_sink.events().is_empty());

    // Editing a Memo item and removing the Auto item emit NoteEvents with prev.id.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::EditNoteItem {
        note: prev.id.clone(),
        at: memo_at,
        old_text: "Previous memo item".to_string(),
        new_text: "Edited previous memo".to_string(),
    }));
    let _ = engine.handle(PipelineInput::Ui(UiCommand::RemoveNoteItem {
        note: prev.id.clone(),
        at: auto_at,
        text: "Previous auto point".to_string(),
    }));

    // No unsolicited UiUpdate::Notes should have overwritten PreviousNote.
    let notes_updates_after = ui
        .updates()
        .iter()
        .filter(|u| matches!(u, UiUpdate::Notes(_)))
        .count();
    assert_eq!(notes_updates_after, notes_updates_before);

    let events = note_sink.events();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0],
        NoteEvent::ItemEdited {
            id: prev.id.clone(),
            at: memo_at,
            old_text: "Previous memo item".to_string(),
            new_text: "Edited previous memo".to_string(),
        }
    );
    assert_eq!(
        events[1],
        NoteEvent::ItemRemoved {
            id: prev.id.clone(),
            at: auto_at,
            text: "Previous auto point".to_string(),
        }
    );

    // If user subsequently presses F8 to resume the previous note, resumed NotesView matches edits.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    let resumed_view = last_notes_view(&ui);
    assert_eq!(resumed_view.id.as_ref(), Some(&prev.id));
    assert_eq!(resumed_view.keynotes.len(), 1);
    assert_eq!(resumed_view.keynotes[0].text, "Edited previous memo");
    assert_eq!(resumed_view.keynotes[0].kind, KeynoteKind::Memo);
}

#[test]
fn h1_load_annotations_scans_notes_folder_off_thread_filters_bounds_and_skips_bad_files() {
    let dir = TempDir::new("load_annotations");
    let t_before = ts_kst(2026, 11, 20, 9, 0, 0);
    let t_from = ts_kst(2026, 11, 20, 10, 0, 0);
    let t_mid1 = ts_kst(2026, 11, 20, 10, 15, 0);
    let t_mid2 = ts_kst(2026, 11, 20, 10, 30, 0);
    let t_to = ts_kst(2026, 11, 20, 11, 0, 0);
    let t_after = ts_kst(2026, 11, 20, 12, 0, 0);

    // Older note spanning before -> inside range.
    let mut note_a = NoteRecord::new(
        NoteId("20261120-090000".to_string()),
        "RTT 2026-11-20 09:00".to_string(),
        t_before,
        NotesExport::Off,
    );
    note_a.push_keynotes(vec![
        Keynote {
            at: t_before,
            text: "Too early".to_string(),
            kind: KeynoteKind::Auto,
        },
        Keynote {
            at: t_from,
            text: "Exact lower bound pin".to_string(),
            kind: KeynoteKind::Pinned,
        },
        Keynote {
            at: t_mid2,
            text: "Later memo from note A".to_string(),
            kind: KeynoteKind::Memo,
        },
    ]);
    save_note(dir.path(), &note_a, kst()).expect("save note_a");

    // Second note spanning inside -> after range, plus a summary block.
    let mut note_b = NoteRecord::new(
        NoteId("20261120-101000".to_string()),
        "RTT 2026-11-20 10:10".to_string(),
        t_mid1,
        NotesExport::Off,
    );
    note_b.push_keynotes(vec![
        Keynote {
            at: t_mid1,
            text: "Auto point in note B".to_string(),
            kind: KeynoteKind::Auto,
        },
        Keynote {
            at: t_to,
            text: "Exact upper bound memo".to_string(),
            kind: KeynoteKind::Memo,
        },
        Keynote {
            at: t_after,
            text: "Too late".to_string(),
            kind: KeynoteKind::Pinned,
        },
    ]);
    note_b.push_summary(t_mid2, "## Overview\nIgnored by annotations.".to_string());
    save_note(dir.path(), &note_b, kst()).expect("save note_b");

    // Non-note / corrupt files in notes/ must be skipped cleanly.
    let notes_dir = rtt_notes::notes_dir(dir.path());
    fs::write(notes_dir.join(REVIEWS_FILE_NAME), r#"{"proposals":[]}"#).expect("write reviews");
    fs::write(notes_dir.join("corrupt.json"), "{not valid json").expect("write corrupt");
    fs::write(notes_dir.join("20261120-101000.json.tmp.99.0"), "{}").expect("write tmp");

    let store = DataStore::with_offset(dir.path(), "annot-load-test", kst());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = PipelineDeps::production(
        Config::default(),
        store,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        ui.clone(),
        StopToken::new(),
    )
    .with_utc_offset(kst());

    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Request LoadAnnotations: queued on IO lane, not yet delivered until IO worker runs.
    driver.send_command(UiCommand::LoadAnnotations {
        from: t_from,
        to: t_to,
    });
    assert!(all_annotations_updates(&ui).is_empty());
    assert_eq!(spawner.run_all(), 1);
    driver.drain_inbox();

    let updates = all_annotations_updates(&ui);
    assert_eq!(updates.len(), 1);
    assert_eq!(
        updates[0],
        vec![
            Annotation {
                at: t_from,
                kind: KeynoteKind::Pinned,
                text: "Exact lower bound pin".to_string(),
                note: note_a.id.clone(),
            },
            Annotation {
                at: t_mid1,
                kind: KeynoteKind::Auto,
                text: "Auto point in note B".to_string(),
                note: note_b.id.clone(),
            },
            Annotation {
                at: t_mid2,
                kind: KeynoteKind::Memo,
                text: "Later memo from note A".to_string(),
                note: note_a.id.clone(),
            },
            Annotation {
                at: t_to,
                kind: KeynoteKind::Memo,
                text: "Exact upper bound memo".to_string(),
                note: note_b.id.clone(),
            },
        ]
    );

    // Inverted range (from > to) immediately emits empty Annotations without spawning IO.
    driver.send_command(UiCommand::LoadAnnotations {
        from: t_to,
        to: t_from,
    });
    assert_eq!(spawner.run_all(), 0);
    let updates2 = all_annotations_updates(&ui);
    assert_eq!(updates2.len(), 2);
    assert!(updates2[1].is_empty());
}

#[test]
fn h1_load_annotations_handles_missing_store_or_missing_notes_dir() {
    // 1. In-memory engine without store immediately emits empty Annotations.
    let ui_mem = Arc::new(RecordingUiSink::new());
    let deps_mem = in_memory_deps(
        Config::default(),
        Arc::new(ManualClock::new(Timestamp::from_millis(0))),
        ui_mem.clone(),
    );
    let mut driver_mem = PipelineDriver::new(deps_mem, Arc::new(InlineSpawner));
    driver_mem.send_command(UiCommand::LoadAnnotations {
        from: Timestamp::from_millis(0),
        to: Timestamp::from_millis(10_000),
    });
    assert_eq!(all_annotations_updates(&ui_mem), vec![Vec::new()]);

    // 2. Store with empty data_dir (no notes/ subfolder) emits empty Annotations.
    let dir = TempDir::new("empty_notes_dir");
    let store = DataStore::with_offset(dir.path(), "annot-empty-dir", kst());
    let ui_disk = Arc::new(RecordingUiSink::new());
    let deps_disk = PipelineDeps::production(
        Config::default(),
        store,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        ui_disk.clone(),
        StopToken::new(),
    )
    .with_utc_offset(kst());
    let mut driver_disk = PipelineDriver::new(deps_disk, Arc::new(InlineSpawner));
    driver_disk.send_command(UiCommand::LoadAnnotations {
        from: Timestamp::from_millis(0),
        to: Timestamp::from_millis(10_000),
    });
    assert_eq!(all_annotations_updates(&ui_disk), vec![Vec::new()]);
}

//! Tests for continuing a previous note via F8 (`docs/resume-plan.md` 3.3 & 6).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    ActionItem, BriefOutput, BriefRequest, CancelToken, CaptionEvent, Clock, Config,
    FixedAvailability, FixedLanguages, Keynote, KeynoteOutput, KeynoteRequest, LanguageSettings,
    LlmError, NoteEvent, NoteId, NoteSink, NoteTaker, NotesExport, NotesSettings, NotesView, Phase,
    SentenceId, SentenceUpdate, SharedNotesSettings, Speaker, StopToken, SummaryOutput,
    SummaryRequest, SummaryState, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_notes::{
    load_note_from_path, note_json_path, note_md_path, save_note, NoteBlock, NoteRecord,
    NotesService,
};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineAction, PipelineDeps, PipelineDriver, PipelineEngine,
    PipelineInput, WorkerKind, MISSING_KEY_NOTICE, MISSING_KEY_REPLY_MESSAGE,
    NO_CAPTIONS_TO_SUMMARIZE_MESSAGE, NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE,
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
            "rtt-pipeline-resume-notes-{prefix}-{}-{seq}",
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

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, ms: u16) -> Timestamp {
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}+09:00");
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

struct RecordingNoteTaker {
    keynote_reqs: Mutex<Vec<KeynoteRequest>>,
    summary_reqs: Mutex<Vec<SummaryRequest>>,
    brief_reqs: Mutex<Vec<BriefRequest>>,
    keynote_items: Mutex<Vec<String>>,
    summary_md: Mutex<String>,
    brief_out: Mutex<BriefOutput>,
}

impl RecordingNoteTaker {
    fn new() -> Self {
        Self {
            keynote_reqs: Mutex::new(Vec::new()),
            summary_reqs: Mutex::new(Vec::new()),
            brief_reqs: Mutex::new(Vec::new()),
            keynote_items: Mutex::new(vec!["New key point".to_string()]),
            summary_md: Mutex::new("## Summary\nContinued summary.".to_string()),
            brief_out: Mutex::new(BriefOutput {
                decisions: vec!["Ship v1".to_string()],
                actions: vec![ActionItem {
                    task: "Verify rollout".to_string(),
                    owner: None,
                    due: None,
                }],
                questions: Vec::new(),
            }),
        }
    }

    fn keynote_reqs(&self) -> Vec<KeynoteRequest> {
        self.keynote_reqs.lock().expect("lock").clone()
    }

    fn summary_reqs(&self) -> Vec<SummaryRequest> {
        self.summary_reqs.lock().expect("lock").clone()
    }

    fn brief_reqs(&self) -> Vec<BriefRequest> {
        self.brief_reqs.lock().expect("lock").clone()
    }
}

impl NoteTaker for RecordingNoteTaker {
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        _cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        self.keynote_reqs.lock().expect("lock").push(req.clone());
        Ok(KeynoteOutput {
            items: self.keynote_items.lock().expect("lock").clone(),
            usage: Usage::default(),
        })
    }

    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        _cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        self.summary_reqs.lock().expect("lock").push(req.clone());
        let md = self.summary_md.lock().expect("lock").clone();
        on_delta(&md);
        Ok(SummaryOutput {
            markdown: md,
            usage: Usage::default(),
        })
    }

    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        self.brief_reqs.lock().expect("lock").push(req.clone());
        Ok(self.brief_out.lock().expect("lock").clone())
    }
}

fn seed_previous_note(dir: &Path, started_at: Timestamp) -> NoteRecord {
    let mut rec = NoteRecord::new(
        NoteId("20261129-140000".to_string()),
        "RTT 2026-11-29 14:00".to_string(),
        started_at,
        NotesExport::Off,
    );
    rec.push_keynotes(vec![Keynote {
        at: started_at.add_ms(60_000),
        text: "Original key point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    rec.push_summary(
        started_at.add_ms(120_000),
        "## Overview\nOriginal summary.".to_string(),
    );
    rec.ended = true;
    save_note(dir, &rec, kst()).expect("save previous note");
    rec
}

fn latest_notes_view(ui: &RecordingUiSink) -> NotesView {
    ui.updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Notes(v) => Some(v),
            _ => None,
        })
        .expect("notes view")
}

struct TestDepsConfig {
    config: Config,
    store: Option<DataStore>,
    clock: ManualClock,
    ui: Arc<RecordingUiSink>,
    note_taker: Arc<dyn NoteTaker>,
    note_sink: Arc<dyn NoteSink>,
    notes_settings: NotesSettings,
    llm_available: bool,
}

fn make_deps(opts: TestDepsConfig) -> PipelineDeps {
    PipelineDeps {
        config: opts.config,
        store: opts.store,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui: opts.ui,
        clock: Arc::new(opts.clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(opts.llm_available)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: opts.note_taker,
        note_sink: opts.note_sink,
        notes: SharedNotesSettings::new(opts.notes_settings),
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
fn resume_previous_note_emits_resumed_loads_exact_range_and_summarizes_chronologically() {
    let dir = TempDir::new("basic_resume");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let prev = seed_previous_note(dir.path(), note_start);

    // Seed history: one line BEFORE note_start (excluded), two lines INSIDE [note_start, run_start].
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    seed_store
        .append_history_with_speaker(
            SentenceId(1),
            note_start.add_ms(-1_000),
            "Before note started",
            "이전",
            "m",
            Some(Speaker::Them),
        )
        .unwrap();
    seed_store
        .append_history_with_speaker(
            SentenceId(2),
            note_start,
            "Hist line 1",
            "과거 1",
            "m",
            Some(Speaker::Them),
        )
        .unwrap();
    seed_store
        .append_history_with_speaker(
            SentenceId(3),
            note_start.add_ms(30_000),
            "Hist line 2",
            "과거 2",
            "m",
            Some(Speaker::Me),
        )
        .unwrap();

    // Part A: Verify exact PipelineAction::LoadNoteLines bounds directly on PipelineEngine.
    {
        let ui = Arc::new(RecordingUiSink::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let mut engine = PipelineEngine::new(
            Config {
                history_enabled: true,
                partial_translation: false,
                ..Config::default()
            },
            Arc::new(ManualClock::new(run_start)),
            ui.clone(),
            Some(DataStore::with_offset(dir.path(), "eng", kst())),
            kst(),
            true,
            Vec::new(),
        )
        .with_history_load_limit(0)
        .with_note_sink(note_sink.clone())
        .with_notes_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }));
        engine.start();

        let actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            PipelineAction::LoadNoteLines {
                note_id, from, to, ..
            } => {
                assert_eq!(*note_id, prev.id);
                assert_eq!(*from, note_start);
                assert_eq!(*to, run_start);
            }
            other => panic!("expected LoadNoteLines, got {other:?}"),
        }
        let events = note_sink.events();
        assert_eq!(
            events,
            vec![NoteEvent::Resumed {
                id: prev.id.clone()
            }]
        );
        let view = latest_notes_view(&ui);
        assert_eq!(view.id, Some(prev.id.clone()));
        assert_eq!(view.keynotes.len(), 1);
        assert_eq!(
            view.summary,
            SummaryState::Generating {
                text: String::new()
            }
        );
    }

    // Part B: Full driver run with review=true to verify summary lines, brief translations, and Ended.
    let clock = ManualClock::new(run_start);
    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let deps = make_deps(TestDepsConfig {
        config: Config {
            history_enabled: true,
            partial_translation: false,
            ..Config::default()
        },
        store: Some(DataStore::with_offset(dir.path(), "run", kst())),
        clock: clock.clone(),
        ui: Arc::clone(&ui),
        note_taker: note_taker.clone(),
        note_sink: note_sink.clone(),
        notes_settings: NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: true,
        },
        llm_available: true,
    });
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // One current-run closed line before F8 (contentless new note -> moved after historical lines).
    clock.set(run_start.add_ms(5_000));
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Live line 1".to_string(),
        phase: Phase::Closed,
        at: run_start.add_ms(5_000),
    }));

    clock.set(run_start.add_ms(10_000));
    driver.send_command(UiCommand::RequestSummary);

    let sum_reqs = note_taker.summary_reqs();
    assert_eq!(sum_reqs.len(), 1);
    assert_eq!(sum_reqs[0].title, prev.title);
    assert_eq!(sum_reqs[0].keynotes, vec!["Original key point"]);
    let texts: Vec<&str> = sum_reqs[0].lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, vec!["Hist line 1", "Hist line 2", "Live line 1"]);

    // Brief input includes historical translations attached like set_translation.
    let brief_reqs = note_taker.brief_reqs();
    assert_eq!(brief_reqs.len(), 1);
    assert_eq!(brief_reqs[0].lines[0].text, "Hist line 1 / 과거 1");
    assert_eq!(brief_reqs[0].lines[1].text, "Hist line 2 / 과거 2");

    // Events: exactly 1 Resumed, 0 Started, Summary + Brief for prev.id.
    let events = note_sink.events();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, NoteEvent::Resumed { id } if *id == prev.id))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, NoteEvent::Started { .. }))
            .count(),
        0
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, NoteEvent::Summary { id, .. } if *id == prev.id)));

    // ClearLive emits Ended for the resumed note; subsequent F8 does NOT resume again.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });
    assert!(note_sink
        .events()
        .iter()
        .any(|e| matches!(e, NoteEvent::Ended { id } if *id == prev.id)));

    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(note_taker.summary_reqs().len(), 1);
    assert_eq!(
        latest_notes_view(&ui).summary,
        SummaryState::Failed {
            message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
        }
    );
}

#[test]
fn resume_never_resends_historical_lines_for_keynotes_but_sends_moved_and_subsequent_live_lines() {
    let dir = TempDir::new("keynotes_watermark");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let prev = seed_previous_note(dir.path(), note_start);

    // Seed 10 historical lines (>= KEYNOTE_MIN_NEW_LINES=5).
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    for i in 1..=10u64 {
        seed_store
            .append_history(
                SentenceId(i),
                note_start.add_ms((i as i64) * 1_000),
                format!("Old caption {i}"),
                "",
                "m",
            )
            .unwrap();
    }

    let clock = ManualClock::new(run_start);
    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let deps = make_deps(TestDepsConfig {
        config: Config {
            history_enabled: true,
            partial_translation: false,
            notes_interval_s: 30,
            ..Config::default()
        },
        store: Some(DataStore::with_offset(dir.path(), "run", kst())),
        clock: clock.clone(),
        ui: Arc::clone(&ui),
        note_taker: note_taker.clone(),
        note_sink: note_sink.clone(),
        notes_settings: NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        },
        llm_available: true,
    });
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Add 2 live lines before F8 (contentless new note) -> moved as unsent live lines.
    for i in 1..=2u64 {
        clock.set(run_start.add_ms((i as i64) * 1_000));
        driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(i),
            text: format!("Moved live {i}"),
            phase: Phase::Closed,
            at: clock.now(),
        }));
    }

    // Resume via F8.
    clock.set(run_start.add_ms(5_000));
    driver.send_command(UiCommand::RequestSummary);
    assert_eq!(note_taker.summary_reqs().len(), 1);
    assert_eq!(note_taker.summary_reqs()[0].lines.len(), 12);

    // Advance past notes_interval_s and tick: 10 historical lines must NOT trigger keynotes
    // (only 2 moved live lines are unsent, < 5).
    clock.advance_ms(60_000);
    driver.tick();
    assert!(note_taker.keynote_reqs().is_empty());

    // Add 3 more live lines (total 5 unsent live lines) and advance interval -> keynotes run
    // with ONLY the 5 live lines (2 moved + 3 new) and 0 historical lines.
    for i in 3..=5u64 {
        clock.advance_ms(1_000);
        driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(i),
            text: format!("After resume {i}"),
            phase: Phase::Closed,
            at: clock.now(),
        }));
    }
    clock.advance_ms(35_000);
    driver.tick();

    let kn_reqs = note_taker.keynote_reqs();
    assert_eq!(kn_reqs.len(), 1);
    assert_eq!(kn_reqs[0].existing, vec!["Original key point"]);
    let kn_lines: Vec<&str> = kn_reqs[0].lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        kn_lines,
        vec![
            "Moved live 1",
            "Moved live 2",
            "After resume 3",
            "After resume 4",
            "After resume 5",
        ]
    );
    let events = note_sink.events();
    assert!(events
        .iter()
        .any(|e| matches!(e, NoteEvent::Keynotes { id, .. } if *id == prev.id)));
    assert!(!events
        .iter()
        .any(|e| matches!(e, NoteEvent::Started { .. })));
}

#[test]
fn resume_during_load_ignores_repeat_f8_keeps_incoming_lines_after_history_and_drops_late_after_clear(
) {
    let dir = TempDir::new("during_load");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let prev = seed_previous_note(dir.path(), note_start);

    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    seed_store
        .append_history(SentenceId(1), note_start.add_ms(1_000), "Hist A", "", "m")
        .unwrap();

    // Subcase 1: repeat F8 ignored during load; caption arriving during load lands AFTER history.
    {
        let clock = ManualClock::new(run_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let spawner = Arc::new(ManualSpawner::new());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                partial_translation: false,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run1", kst())),
            clock: clock.clone(),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

        driver.send_command(UiCommand::RequestSummary);
        assert_eq!(spawner.pending_io_count(), 1);

        // Repeat F8 while LoadNoteLines is pending -> ignored.
        driver.send_command(UiCommand::RequestSummary);
        assert_eq!(spawner.pending_io_count(), 1);
        assert_eq!(note_sink.events().len(), 1);

        // Caption arrives while LoadNoteLines is pending.
        clock.set(run_start.add_ms(2_000));
        driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(1),
            text: "Arrived during load".to_string(),
            phase: Phase::Closed,
            at: clock.now(),
        }));

        // Complete LoadNoteLines -> dispatches StartSummary with [Hist A, Arrived during load].
        assert!(spawner.run_next_io());
        driver.drain_inbox();
        assert_eq!(spawner.pending_count_of(WorkerKind::Notes), 1);
        assert!(spawner.run_next_of(WorkerKind::Notes));
        driver.drain_inbox();

        let sum_reqs = note_taker.summary_reqs();
        assert_eq!(sum_reqs.len(), 1);
        let texts: Vec<&str> = sum_reqs[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["Hist A", "Arrived during load"]);
    }

    // Subcase 2: ClearLive during load ends the resumed note and drops the late NoteLinesLoaded.
    {
        let clock = ManualClock::new(run_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let spawner = Arc::new(ManualSpawner::new());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                partial_translation: false,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run2", kst())),
            clock,
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

        driver.send_command(UiCommand::RequestSummary);
        assert_eq!(spawner.pending_io_count(), 1);

        driver.send_command(UiCommand::ClearLive {
            keep_from: SentenceId(1),
        });
        assert_eq!(
            note_sink.events(),
            vec![
                NoteEvent::Resumed {
                    id: prev.id.clone()
                },
                NoteEvent::Ended { id: prev.id },
            ]
        );

        // Late NoteLinesLoaded arrives -> discarded, no summary dispatched.
        assert!(spawner.run_next_io());
        driver.drain_inbox();
        assert_eq!(spawner.pending_count_of(WorkerKind::Notes), 0);
        assert!(note_taker.summary_reqs().is_empty());
        assert_eq!(latest_notes_view(&ui), NotesView::default());
    }
}

#[test]
fn resume_zero_lines_fails_with_no_saved_captions_message_and_keeps_note_continued() {
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    // Case 1: history enabled, no saved captions on disk (e.g. pruned).
    {
        let dir = TempDir::new("zero_pruned");
        let prev = seed_previous_note(dir.path(), note_start);
        let clock = ManualClock::new(run_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                partial_translation: false,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run", kst())),
            clock: clock.clone(),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

        driver.send_command(UiCommand::RequestSummary);
        assert!(note_taker.summary_reqs().is_empty());
        let view = latest_notes_view(&ui);
        assert_eq!(view.id, Some(prev.id.clone()));
        assert_eq!(
            view.summary,
            SummaryState::Failed {
                message: NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.to_string(),
            }
        );

        // Note remains continued: new live captions attach to prev.id and F8 summarizes them.
        clock.set(run_start.add_ms(5_000));
        driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(1),
            text: "Subsequent live line".to_string(),
            phase: Phase::Closed,
            at: clock.now(),
        }));
        driver.send_command(UiCommand::RequestSummary);
        assert_eq!(note_taker.summary_reqs().len(), 1);
        assert_eq!(
            note_taker.summary_reqs()[0].lines[0].text,
            "Subsequent live line"
        );
        assert!(note_sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Summary { id, .. } if *id == prev.id)));
        assert!(!note_sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Started { .. })));
    }

    // Case 2: history_enabled = false -> fails with NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.
    {
        let dir = TempDir::new("zero_history_off");
        let _prev = seed_previous_note(dir.path(), note_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: false,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run", kst())),
            clock: ManualClock::new(run_start),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink,
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        driver.send_command(UiCommand::RequestSummary);
        assert!(note_taker.summary_reqs().is_empty());
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.to_string(),
            }
        );
    }

    // Case 3: storage read error -> log::warn only (no Notice) + NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.
    {
        let dir = TempDir::new("zero_read_err");
        let prev = seed_previous_note(dir.path(), note_start);
        let ui = Arc::new(RecordingUiSink::new());
        let mut engine = PipelineEngine::new(
            Config {
                history_enabled: true,
                ..Config::default()
            },
            Arc::new(ManualClock::new(run_start)),
            ui.clone(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            kst(),
            true,
            Vec::new(),
        )
        .with_history_load_limit(0)
        .with_notes_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }));
        engine.start();
        let actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
        assert!(matches!(
            actions.first(),
            Some(PipelineAction::LoadNoteLines { .. })
        ));
        let next_actions = engine.handle(PipelineInput::NoteLinesLoaded {
            note_id: prev.id,
            result: Err("simulated I/O failure".to_string()),
        });
        assert!(next_actions.is_empty());
        assert!(ui.notices().is_empty());
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.to_string(),
            }
        );
    }
}

#[test]
fn resume_candidate_cleared_after_current_note_content_and_respects_notes_off_and_missing_key() {
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    // 1. Current note gains keynotes -> candidate discarded -> F8 summarizes current note, not previous.
    {
        let dir = TempDir::new("after_content");
        let prev = seed_previous_note(dir.path(), note_start);
        let clock = ManualClock::new(run_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                partial_translation: false,
                notes_interval_s: 30,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run", kst())),
            clock: clock.clone(),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert_eq!(ui.previous_notes().len(), 1);

        for i in 1..=5u64 {
            clock.advance_ms(1_000);
            driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(i),
                text: format!("Current note line {i}"),
                phase: Phase::Closed,
                at: clock.now(),
            }));
        }
        clock.advance_ms(35_000);
        driver.tick();
        assert_eq!(note_taker.keynote_reqs().len(), 1);

        // Press F8 -> summarizes CURRENT note (not prev.id).
        driver.send_command(UiCommand::RequestSummary);
        let events = note_sink.events();
        assert!(!events
            .iter()
            .any(|e| matches!(e, NoteEvent::Resumed { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e, NoteEvent::Started { id, .. } if *id != prev.id)));
        assert_eq!(note_taker.summary_reqs().len(), 1);
        assert_ne!(note_taker.summary_reqs()[0].title, prev.title);

        // After ClearLive, pressing F8 does NOT fall back to prev.
        driver.send_command(UiCommand::ClearLive {
            keep_from: SentenceId(6),
        });
        driver.send_command(UiCommand::RequestSummary);
        assert_eq!(note_taker.summary_reqs().len(), 1);
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
            }
        );
    }

    // 2. Notes disabled -> no PreviousNote, no candidate, F8 behaves as before.
    {
        let dir = TempDir::new("notes_off");
        let _prev = seed_previous_note(dir.path(), note_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run", kst())),
            clock: ManualClock::new(run_start),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: false,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: true,
        });
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert!(ui.previous_notes().is_empty());

        driver.send_command(UiCommand::RequestSummary);
        assert!(note_sink.events().is_empty());
        assert!(note_taker.summary_reqs().is_empty());
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
            }
        );
    }

    // 3. Missing API key -> existing missing-key path unchanged (no Resumed, no LoadNoteLines).
    {
        let dir = TempDir::new("missing_key");
        let _prev = seed_previous_note(dir.path(), note_start);
        let ui = Arc::new(RecordingUiSink::new());
        let note_taker = Arc::new(RecordingNoteTaker::new());
        let note_sink = Arc::new(RecordingNoteSink::default());
        let deps = make_deps(TestDepsConfig {
            config: Config {
                history_enabled: true,
                ..Config::default()
            },
            store: Some(DataStore::with_offset(dir.path(), "run", kst())),
            clock: ManualClock::new(run_start),
            ui: Arc::clone(&ui),
            note_taker: note_taker.clone(),
            note_sink: note_sink.clone(),
            notes_settings: NotesSettings {
                enabled: true,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            },
            llm_available: false,
        });
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert_eq!(ui.previous_notes().len(), 1);

        driver.send_command(UiCommand::RequestSummary);
        assert!(note_sink.events().is_empty());
        assert!(note_taker.summary_reqs().is_empty());
        assert!(ui.notices().iter().any(|n| n == MISSING_KEY_NOTICE));
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            }
        );
    }
}

#[test]
fn resume_end_to_end_with_notes_service_appends_summary_to_existing_note_file() {
    let dir = TempDir::new("e2e_notes_service");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let prev = seed_previous_note(dir.path(), note_start);

    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    seed_store
        .append_history(
            SentenceId(1),
            note_start.add_ms(10_000),
            "Earlier discussion point",
            "이전 논의",
            "m",
        )
        .unwrap();

    let ui = Arc::new(RecordingUiSink::new());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    });
    let notes_service = NotesService::start(
        dir.path().to_path_buf(),
        settings.clone(),
        Arc::clone(&ui) as Arc<dyn rtt_core::UiSink>,
        kst(),
    );
    let note_taker = Arc::new(RecordingNoteTaker::new());
    let deps = PipelineDeps {
        config: Config {
            history_enabled: true,
            partial_translation: false,
            ..Config::default()
        },
        store: Some(DataStore::with_offset(dir.path(), "run", kst())),
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui: ui.clone(),
        clock: Arc::new(ManualClock::new(run_start)),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: note_taker.clone(),
        note_sink: notes_service.clone(),
        notes: settings,
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    };
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_command(UiCommand::RequestSummary);
    assert!(notes_service.wait_idle(Duration::from_secs(5)));

    // Existing blocks preserved, new summary appended, ended=false while still active.
    let mid = load_note_from_path(&note_json_path(dir.path(), &prev.id)).expect("load resumed");
    assert_eq!(mid.title, prev.title);
    assert_eq!(mid.started_at, prev.started_at);
    assert!(!mid.ended);
    assert_eq!(mid.blocks.len(), 3);
    assert!(matches!(&mid.blocks[0], NoteBlock::Keynotes { items } if items.len() == 1));
    assert!(
        matches!(&mid.blocks[1], NoteBlock::Summary { markdown, .. } if markdown.contains("Original summary."))
    );
    assert!(
        matches!(&mid.blocks[2], NoteBlock::Summary { markdown, .. } if markdown.contains("Continued summary."))
    );

    // Shutdown / ClearLive marks ended=true and renders both summaries in .md.
    driver.shutdown();
    notes_service.shutdown(Duration::from_secs(5));
    let final_rec = load_note_from_path(&note_json_path(dir.path(), &prev.id)).expect("load final");
    assert!(final_rec.ended);
    let md = fs::read_to_string(note_md_path(dir.path(), &prev.id)).expect("read md");
    assert!(md.contains("Original key point"));
    assert!(md.contains("Original summary."));
    assert!(md.contains("Continued summary."));
}

#[test]
fn resume_prepending_historical_lines_enforces_transcript_char_cap() {
    let dir = TempDir::new("char_cap");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let _prev = seed_previous_note(dir.path(), note_start);

    // 4 historical lines of 100_000 chars each (> NOTES_MAX_TRANSCRIPT_CHARS = 300_000).
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    for i in 1..=4u64 {
        let ch = match i {
            1 => 'a',
            2 => 'b',
            3 => 'c',
            _ => 'd',
        };
        let body: String = std::iter::repeat_n(ch, 100_000).collect();
        seed_store
            .append_history(
                SentenceId(i),
                note_start.add_ms((i as i64) * 1_000),
                body,
                "",
                "m",
            )
            .unwrap();
    }

    let clock = ManualClock::new(run_start);
    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let deps = make_deps(TestDepsConfig {
        config: Config {
            history_enabled: true,
            partial_translation: false,
            ..Config::default()
        },
        store: Some(DataStore::with_offset(dir.path(), "run", kst())),
        clock: clock.clone(),
        ui,
        note_taker: note_taker.clone(),
        note_sink,
        notes_settings: NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        },
        llm_available: true,
    });
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    clock.set(run_start.add_ms(1_000));
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Recent live tail".to_string(),
        phase: Phase::Closed,
        at: clock.now(),
    }));

    driver.send_command(UiCommand::RequestSummary);
    let sum_reqs = note_taker.summary_reqs();
    assert_eq!(sum_reqs.len(), 1);
    assert!(sum_reqs[0].truncated);
    // Oldest ('a' and 'b') dropped so total chars <= 300_000; newest ('c', 'd', live) preserved.
    let first_chars: Vec<Option<char>> = sum_reqs[0]
        .lines
        .iter()
        .map(|l| l.text.chars().next())
        .collect();
    assert_eq!(first_chars, vec![Some('c'), Some('d'), Some('R')]);
}

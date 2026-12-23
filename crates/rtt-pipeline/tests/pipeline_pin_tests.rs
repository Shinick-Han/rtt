//! Pin tests for `rtt-pipeline` queue helpers, job-id allocation, and ended-note results
//! (`docs/finaltidy-plan.md` 4.3 P-P1..P-P5).
//!
//! All tests run strictly offline against `PipelineEngine::handle`, using OS temporary
//! directories cleaned on drop and a thread-isolated capture logger.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, ThreadId};

use log::Level;
use rtt_core::{
    ActionItem, BriefOutput, CancelToken, CaptionEvent, Clock, Config, EntryState, FixedLanguages,
    Keynote, KeynoteKind, KeynoteOutput, Lang, LanguageSettings, LlmError, LogEntry, NoteEvent,
    NoteId, NoteSink, NotesExport, NotesSettings, Phase, SentenceId, SentenceUpdate,
    SharedNotesSettings, Speaker, SummaryOutput, Timestamp, TranslateOutput, UiCommand, UiUpdate,
    Usage,
};
use rtt_notes::{save_note, NoteRecord};
use rtt_pipeline::{
    PipelineAction, PipelineEngine, PipelineInput, SpeakerAttribution, TranslateKind,
    TranslationSwitch, AUTO_SUMMARY_MIN_LINES, KEYNOTE_MIN_NEW_LINES, MISSING_KEY_NOTICE,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, CaptureSource, MicCaptionsState, MicCaptionsSwitch,
    SpeakerParams,
};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{ManualClock, RecordingUiSink};

// ---------------------------------------------------------------------------
// Thread-scoped capture logger (C-2)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedLog {
    level: Level,
    target: String,
    message: String,
}

struct ThreadCaptureLogger {
    by_thread: Mutex<HashMap<ThreadId, Vec<CapturedLog>>>,
}

impl log::Log for ThreadCaptureLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if !record.target().starts_with("rtt_pipeline") {
            return;
        }
        let tid = thread::current().id();
        let entry = CapturedLog {
            level: record.level(),
            target: record.target().to_string(),
            message: format!("{}", record.args()),
        };
        let mut map = self.by_thread.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(tid).or_default().push(entry);
    }

    fn flush(&self) {}
}

fn capture_logger() -> &'static ThreadCaptureLogger {
    static INSTALLED: OnceLock<&'static ThreadCaptureLogger> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let logger: &'static ThreadCaptureLogger = Box::leak(Box::new(ThreadCaptureLogger {
            by_thread: Mutex::new(HashMap::new()),
        }));
        log::set_logger(logger).expect("install thread capture logger");
        log::set_max_level(log::LevelFilter::Trace);
        logger
    })
}

fn clear_thread_logs() {
    let logger = capture_logger();
    let tid = thread::current().id();
    let mut map = logger.by_thread.lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&tid);
}

fn take_thread_logs() -> Vec<CapturedLog> {
    let logger = capture_logger();
    let tid = thread::current().id();
    let mut map = logger.by_thread.lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&tid).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Shared offline test helpers
// ---------------------------------------------------------------------------

static PIN_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = PIN_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-pin-{tag}-{}-{seq}",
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
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00 offset")
}

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, ms: u16) -> Timestamp {
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}+09:00");
    parse_rfc3339_timestamp(&raw).expect("valid RFC 3339 timestamp")
}

fn caption_input(id: u64, text: &str, phase: Phase, at: Timestamp) -> PipelineInput {
    PipelineInput::Caption(CaptionEvent::Sentence(SentenceUpdate {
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
        at,
    }))
}

fn sample_usage() -> Usage {
    Usage {
        model: "gpt-5.4-mini".to_string(),
        input_tokens: 1_000,
        cached_input_tokens: 0,
        output_tokens: 200,
    }
}

fn translate_ok(text: &str) -> Result<TranslateOutput, LlmError> {
    Ok(TranslateOutput {
        text: text.to_string(),
        usage: sample_usage(),
        latency_ms: 10,
    })
}

fn same_lang_en() -> Arc<FixedLanguages> {
    Arc::new(FixedLanguages(LanguageSettings {
        heard: Some(Lang::En),
        target: Lang::En,
    }))
}

fn en_to_ko_langs() -> Arc<FixedLanguages> {
    Arc::new(FixedLanguages(LanguageSettings {
        heard: Some(Lang::En),
        target: Lang::Ko,
    }))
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
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn clear(&self) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl NoteSink for RecordingNoteSink {
    fn send(&self, event: NoteEvent) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event);
    }
}

struct ScriptedActivityMeter {
    sys_running: AtomicBool,
    mic_running: AtomicBool,
    sys_activity: Mutex<Activity>,
    mic_activity: Mutex<Activity>,
}

impl ScriptedActivityMeter {
    fn new(sys: Activity, mic: Activity) -> Self {
        Self {
            sys_running: AtomicBool::new(true),
            mic_running: AtomicBool::new(true),
            sys_activity: Mutex::new(sys),
            mic_activity: Mutex::new(mic),
        }
    }

    fn set_activities(&self, sys: Activity, mic: Activity) {
        *self.sys_activity.lock().unwrap_or_else(|e| e.into_inner()) = sys;
        *self.mic_activity.lock().unwrap_or_else(|e| e.into_inner()) = mic;
    }
}

impl ActivityMeter for ScriptedActivityMeter {
    fn start(&self) -> Result<(), AudioError> {
        self.sys_running.store(true, Ordering::SeqCst);
        self.mic_running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {
        self.sys_running.store(false, Ordering::SeqCst);
        self.mic_running.store(false, Ordering::SeqCst);
    }

    fn is_running(&self, source: CaptureSource) -> bool {
        match source {
            CaptureSource::SystemOutput => self.sys_running.load(Ordering::SeqCst),
            CaptureSource::Microphone => self.mic_running.load(Ordering::SeqCst),
        }
    }

    fn activity(&self, source: CaptureSource, _from: Timestamp, _to: Timestamp) -> Activity {
        match source {
            CaptureSource::SystemOutput => {
                *self.sys_activity.lock().unwrap_or_else(|e| e.into_inner())
            }
            CaptureSource::Microphone => {
                *self.mic_activity.lock().unwrap_or_else(|e| e.into_inner())
            }
        }
    }

    fn take_failure(&self) -> Option<AudioError> {
        None
    }
}

fn active_mic_switch() -> Arc<MicCaptionsSwitch> {
    let sw = Arc::new(MicCaptionsSwitch::new());
    sw.set_desired(true);
    sw.set_state(MicCaptionsState::On);
    sw
}

fn them_activity() -> (Activity, Activity) {
    (
        Activity {
            voiced_ms: 800,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
    )
}

fn me_activity() -> (Activity, Activity) {
    (
        Activity {
            voiced_ms: 0,
            covered_ms: 1_500,
        },
        Activity {
            voiced_ms: 800,
            covered_ms: 1_500,
        },
    )
}

fn describe_actions(actions: &[PipelineAction]) -> Vec<String> {
    actions
        .iter()
        .map(|a| match a {
            PipelineAction::StartTranslate {
                job_id,
                kind,
                seq,
                attempt,
                request,
                ..
            } => format!(
                "StartTranslate(job_id={job_id}, kind={kind:?}, id={}, seq={seq}, attempt={attempt}, text={:?})",
                request.id, request.text
            ),
            PipelineAction::StartKeynotes {
                job_id,
                note_id,
                batch_end_seq,
                ..
            } => format!(
                "StartKeynotes(job_id={job_id}, note_id={}, batch_end_seq={batch_end_seq})",
                note_id.0
            ),
            PipelineAction::StartSummary {
                job_id,
                note_id,
                auto,
                title,
                ..
            } => format!(
                "StartSummary(job_id={job_id}, note_id={}, auto={auto}, title={title:?})",
                note_id.0
            ),
            PipelineAction::StartBrief {
                job_id, note_id, ..
            } => format!("StartBrief(job_id={job_id}, note_id={})", note_id.0),
            PipelineAction::LoadNoteLines {
                note_id, from, to, ..
            } => format!(
                "LoadNoteLines(note_id={}, from={}, to={})",
                note_id.0,
                from.as_millis(),
                to.as_millis()
            ),
            other => format!("Other({other:?})"),
        })
        .collect()
}

fn extract_translate(
    actions: &[PipelineAction],
) -> (u64, SentenceId, u64, TranslateKind, String, u8, CancelToken) {
    for a in actions {
        if let PipelineAction::StartTranslate {
            job_id,
            kind,
            seq,
            attempt,
            request,
            cancel,
        } = a
        {
            return (
                *job_id,
                request.id,
                *seq,
                *kind,
                request.text.clone(),
                *attempt,
                cancel.clone(),
            );
        }
    }
    panic!(
        "expected StartTranslate action, got: {:?}",
        describe_actions(actions)
    );
}

fn extract_keynotes(actions: &[PipelineAction]) -> (u64, NoteId, u64, Timestamp) {
    for a in actions {
        if let PipelineAction::StartKeynotes {
            job_id,
            note_id,
            batch_end_seq,
            last_line_at,
            ..
        } = a
        {
            return (*job_id, note_id.clone(), *batch_end_seq, *last_line_at);
        }
    }
    panic!(
        "expected StartKeynotes action, got: {:?}",
        describe_actions(actions)
    );
}

fn extract_summary(actions: &[PipelineAction]) -> (u64, NoteId, bool, String) {
    for a in actions {
        if let PipelineAction::StartSummary {
            job_id,
            note_id,
            auto,
            title,
            ..
        } = a
        {
            return (*job_id, note_id.clone(), *auto, title.clone());
        }
    }
    panic!(
        "expected StartSummary action, got: {:?}",
        describe_actions(actions)
    );
}

fn extract_brief(actions: &[PipelineAction]) -> (u64, NoteId) {
    for a in actions {
        if let PipelineAction::StartBrief {
            job_id, note_id, ..
        } = a
        {
            return (*job_id, note_id.clone());
        }
    }
    panic!(
        "expected StartBrief action, got: {:?}",
        describe_actions(actions)
    );
}

fn notes_settings(enabled: bool, auto_summary: bool, review: bool) -> SharedNotesSettings {
    SharedNotesSettings::new(NotesSettings {
        enabled,
        auto_summary,
        export: NotesExport::Off,
        review,
    })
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
        text: "Earlier key point".to_string(),
        kind: KeynoteKind::Auto,
    }]);
    rec.push_summary(
        started_at.add_ms(120_000),
        "## Overview\nEarlier summary.".to_string(),
    );
    rec.ended = true;
    save_note(dir, &rec, kst()).expect("save seeded note");
    rec
}

// ---------------------------------------------------------------------------
// P-P1: Disabling translation (E-1: enforce_translation_disabled -> complete_closed_without_translation)
// ---------------------------------------------------------------------------

#[test]
fn pin_pipeline_p1_disable_translation_finalizes_in_flight_queued_and_open_preserves_done_and_writes_history(
) {
    let dir = TempDir::new("p1-inflight");
    let base = ts_kst(2026, 11, 29, 10, 0, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let switch = TranslationSwitch::enabled();
    let store = DataStore::with_offset(dir.path(), "sess-p1-inflight", kst());

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 10,
        partial_interval_ms: 1_000,
        history_enabled: true,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        Some(store),
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(en_to_ko_langs())
    .with_translation_switch(switch.clone());
    engine.start();

    // #1: Already translated closed sentence.
    let actions = engine.handle(caption_input(
        1,
        "Already translated.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    assert_eq!(
        (job1, id1, kind1),
        (1, SentenceId(1), TranslateKind::Closed)
    );
    let actions = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: translate_ok("Translated one."),
    });
    assert!(actions.is_empty());

    // #2: Already completed without translation (closed while switch was off, then switch back on).
    switch.set(false);
    let actions = engine.handle(caption_input(
        2,
        "Already caption only.",
        Phase::Closed,
        base.add_ms(200),
    ));
    assert!(actions.is_empty());
    switch.set(true);

    // #3: Open with partial translation applied, then closed and dispatched as in_flight_closed.
    let actions = engine.handle(caption_input(
        3,
        "Sentence three in flight",
        Phase::Open,
        base.add_ms(300),
    ));
    let (pjob3, pid3, pseq3, pkind3, ptext3, pattempt3, _) = extract_translate(&actions);
    assert_eq!(
        (pjob3, pid3, pkind3),
        (2, SentenceId(3), TranslateKind::Partial)
    );
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: pjob3,
        sentence_id: pid3,
        seq: pseq3,
        kind: pkind3,
        source_text: ptext3,
        attempt: pattempt3,
        outcome: translate_ok("Partial three."),
    });
    let actions = engine.handle(caption_input(
        3,
        "Sentence three in flight.",
        Phase::Closed,
        base.add_ms(400),
    ));
    let (job3, id3, seq3, kind3, text3, attempt3, cancel3) = extract_translate(&actions);
    assert_eq!(
        (job3, id3, kind3),
        (3, SentenceId(3), TranslateKind::Closed)
    );

    // #4 and #5: Two queued closed sentences waiting behind #3.
    let actions = engine.handle(caption_input(
        4,
        "Queued closed one.",
        Phase::Closed,
        base.add_ms(500),
    ));
    assert!(actions.is_empty());
    let actions = engine.handle(caption_input(
        5,
        "Queued closed two.",
        Phase::Closed,
        base.add_ms(600),
    ));
    assert!(actions.is_empty());
    assert_eq!(engine.queued_closed_count(), 2);

    // #6: Open sentence currently translating as in_flight_partial.
    let actions = engine.handle(caption_input(
        6,
        "Open sentence translating now",
        Phase::Open,
        base.add_ms(700),
    ));
    let (job6, id6, seq6, kind6, text6, attempt6, cancel6) = extract_translate(&actions);
    assert_eq!(
        (job6, id6, kind6),
        (4, SentenceId(6), TranslateKind::Partial)
    );

    // Prime stats timestamp so the disable Tick below emits only disable-related UI updates.
    let _ = engine.handle(PipelineInput::Tick);
    ui.clear();

    // Flip translation off and trigger enforce_translation_disabled via Tick.
    switch.set(false);
    let disable_actions = engine.handle(PipelineInput::Tick);
    assert!(disable_actions.is_empty());
    assert!(cancel3.is_cancelled());
    assert!(cancel6.is_cancelled());
    assert_eq!(engine.queued_closed_count(), 0);

    // Exact UI updates in order: #6 reverts to Open, then #3/#4/#5 finalize as Done(None).
    // #1 (already translated) and #2 (already completed_without_translation) are NOT re-emitted.
    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(6),
                at: base.add_ms(700),
                source: "Open sentence translating now".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(3),
                at: base.add_ms(400),
                source: "Sentence three in flight.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(4),
                at: base.add_ms(500),
                source: "Queued closed one.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(5),
                at: base.add_ms(600),
                source: "Queued closed two.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    // Exact persisted history on disk: #1 keeps translation; #2..#5 persisted once with None.
    let loaded = load_recent_history(dir.path(), 20);
    assert!(loaded.notices.is_empty());
    let persisted: Vec<(Timestamp, String, Option<String>, EntryState)> = loaded
        .entries
        .into_iter()
        .map(|e| (e.at, e.source, e.translation, e.state))
        .collect();
    assert_eq!(
        persisted,
        vec![
            (
                base.add_ms(100),
                "Already translated.".to_string(),
                Some("Translated one.".to_string()),
                EntryState::Done,
            ),
            (
                base.add_ms(200),
                "Already caption only.".to_string(),
                None,
                EntryState::Done,
            ),
            (
                base.add_ms(400),
                "Sentence three in flight.".to_string(),
                None,
                EntryState::Done,
            ),
            (
                base.add_ms(500),
                "Queued closed one.".to_string(),
                None,
                EntryState::Done,
            ),
            (
                base.add_ms(600),
                "Queued closed two.".to_string(),
                None,
                EntryState::Done,
            ),
        ]
    );

    // Subsequent late results and ticks produce zero actions and zero extra EntryUpserts.
    ui.clear();
    let late_closed = engine.handle(PipelineInput::TranslateResult {
        job_id: job3,
        sentence_id: id3,
        seq: seq3,
        kind: kind3,
        source_text: text3,
        attempt: attempt3,
        outcome: translate_ok("Late closed should drop."),
    });
    let late_partial = engine.handle(PipelineInput::TranslateResult {
        job_id: job6,
        sentence_id: id6,
        seq: seq6,
        kind: kind6,
        source_text: text6,
        attempt: attempt6,
        outcome: translate_ok("Late partial should drop."),
    });
    let next_tick = engine.handle(PipelineInput::Tick);
    assert!(late_closed.is_empty());
    assert!(late_partial.is_empty());
    assert!(next_tick.is_empty());
    assert!(ui.updates().is_empty());
}

#[test]
fn pin_pipeline_p1_disable_translation_finalizes_pending_closed_retry_and_queued() {
    let dir = TempDir::new("p1-retry");
    let base = ts_kst(2026, 11, 29, 10, 5, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let switch = TranslationSwitch::enabled();
    let store = DataStore::with_offset(dir.path(), "sess-p1-retry", kst());

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 10,
        partial_interval_ms: 1_000,
        history_enabled: true,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        Some(store),
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(en_to_ko_langs())
    .with_translation_switch(switch.clone());
    engine.start();

    // #1: Closed, dispatched, fails attempt 0 -> enters pending_closed_retry (ready at +500ms).
    let actions = engine.handle(caption_input(
        1,
        "Retry target sentence.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    let actions = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: Err(LlmError::Timeout),
    });
    assert!(actions.is_empty());

    // #2 and #3: Queued behind the pending retry.
    assert!(engine
        .handle(caption_input(
            2,
            "Queued behind retry one.",
            Phase::Closed,
            base.add_ms(200)
        ))
        .is_empty());
    assert!(engine
        .handle(caption_input(
            3,
            "Queued behind retry two.",
            Phase::Closed,
            base.add_ms(300)
        ))
        .is_empty());
    assert_eq!(engine.queued_closed_count(), 2);

    // #4: Open sentence translating in flight.
    let actions = engine.handle(caption_input(
        4,
        "Open while retry is pending",
        Phase::Open,
        base.add_ms(350),
    ));
    let (_, _, _, kind4, _, _, cancel4) = extract_translate(&actions);
    assert_eq!(kind4, TranslateKind::Partial);

    // Prime stats snapshot, then clear UI.
    let _ = engine.handle(PipelineInput::Tick);
    ui.clear();

    // Flip switch OFF and run Tick.
    switch.set(false);
    let actions = engine.handle(PipelineInput::Tick);
    assert!(actions.is_empty());
    assert!(cancel4.is_cancelled());
    assert_eq!(engine.queued_closed_count(), 0);

    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(4),
                at: base.add_ms(350),
                source: "Open while retry is pending".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(1),
                at: base.add_ms(100),
                source: "Retry target sentence.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(2),
                at: base.add_ms(200),
                source: "Queued behind retry one.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(3),
                at: base.add_ms(300),
                source: "Queued behind retry two.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    let loaded = load_recent_history(dir.path(), 20);
    assert!(loaded.notices.is_empty());
    let persisted: Vec<(Timestamp, String, Option<String>)> = loaded
        .entries
        .into_iter()
        .map(|e| (e.at, e.source, e.translation))
        .collect();
    assert_eq!(
        persisted,
        vec![
            (base.add_ms(100), "Retry target sentence.".to_string(), None),
            (
                base.add_ms(200),
                "Queued behind retry one.".to_string(),
                None
            ),
            (
                base.add_ms(300),
                "Queued behind retry two.".to_string(),
                None
            ),
        ]
    );

    // Advance past retry window and tick: no retry action is emitted even if re-enabled.
    ui.clear();
    clock.advance_ms(600);
    let after_tick = engine.handle(PipelineInput::Tick);
    assert!(after_tick.is_empty());
    assert!(ui.entries().is_empty());
}

// ---------------------------------------------------------------------------
// P-P2: Dropping queued/retrying closed sentences (E-2: all 3 call sites)
// ---------------------------------------------------------------------------

#[test]
fn pin_pipeline_p2_reopen_drops_from_closed_queue_and_updates_backlog_guard() {
    let base = ts_kst(2026, 11, 29, 10, 10, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 10,
        partial_interval_ms: 1_000,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(cfg, clock, ui.clone(), None, kst(), true, Vec::new())
        .with_languages(en_to_ko_langs());
    engine.start();

    // #1 in flight; #2..#7 queued (6 waiting > BACKLOG_PAUSE_THRESHOLD=5 -> partial paused).
    let actions = engine.handle(caption_input(
        1,
        "First in flight.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    for id in 2..=7 {
        let a = engine.handle(caption_input(
            id,
            &format!("Queued sentence {id}."),
            Phase::Closed,
            base.add_ms((id as i64) * 100),
        ));
        assert!(a.is_empty());
    }
    assert_eq!(engine.queued_closed_count(), 6);
    assert!(!engine.is_partial_translation_active());

    // Revert #2, #3, #4 to Open: queue shrinks from 6 to 3 (<= BACKLOG_RESUME_THRESHOLD=3).
    ui.clear();
    let a2 = engine.handle(caption_input(
        2,
        "Reopened two",
        Phase::Open,
        base.add_ms(800),
    ));
    assert!(a2.is_empty());
    assert_eq!(engine.queued_closed_count(), 5);
    assert!(!engine.is_partial_translation_active());

    let a3 = engine.handle(caption_input(
        3,
        "Reopened three",
        Phase::Open,
        base.add_ms(900),
    ));
    assert!(a3.is_empty());
    assert_eq!(engine.queued_closed_count(), 4);
    assert!(!engine.is_partial_translation_active());

    let a4 = engine.handle(caption_input(
        4,
        "Reopened four now",
        Phase::Open,
        base.add_ms(1_000),
    ));
    assert_eq!(engine.queued_closed_count(), 3);
    assert!(engine.is_partial_translation_active());
    // Dropping #4 resumed partial translation and immediately dispatched partial for #4.
    assert_eq!(
        describe_actions(&a4),
        vec![
            "StartTranslate(job_id=2, kind=Partial, id=4, seq=10, attempt=0, text=\"Reopened four now\")"
                .to_string()
        ]
    );

    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(2),
                at: base.add_ms(800),
                source: "Reopened two".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(3),
                at: base.add_ms(900),
                source: "Reopened three".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(4),
                at: base.add_ms(1_000),
                source: "Reopened four now".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(4),
                at: base.add_ms(1_000),
                source: "Reopened four now".to_string(),
                translation: None,
                state: EntryState::Translating,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    // Finishing #1 dispatches #5 (not #2, #3, #4).
    let next_actions = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: translate_ok("Translated first."),
    });
    assert_eq!(
        describe_actions(&next_actions),
        vec![
            "StartTranslate(job_id=3, kind=Closed, id=5, seq=5, attempt=0, text=\"Queued sentence 5.\")"
                .to_string()
        ]
    );
}

#[test]
fn pin_pipeline_p2_reopen_clears_pending_closed_retry_and_dispatches_next() {
    let base = ts_kst(2026, 11, 29, 10, 12, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(en_to_ko_langs());
    engine.start();

    // #1 fails attempt 0 -> enters pending_closed_retry (ready at +500ms).
    let actions = engine.handle(caption_input(
        1,
        "Retry sentence.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: Err(LlmError::Timeout),
    });

    // #2 is queued behind #1's pending retry.
    assert!(engine
        .handle(caption_input(
            2,
            "Waiting behind retry.",
            Phase::Closed,
            base.add_ms(200)
        ))
        .is_empty());

    // Reopening #1 clears pending_closed_retry and immediately dispatches #2.
    ui.clear();
    let reopen_actions = engine.handle(caption_input(
        1,
        "Retry sentence reopened",
        Phase::Open,
        base.add_ms(250),
    ));
    assert_eq!(
        describe_actions(&reopen_actions),
        vec![
            "StartTranslate(job_id=2, kind=Closed, id=2, seq=2, attempt=0, text=\"Waiting behind retry.\")"
                .to_string()
        ]
    );
    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(1),
                at: base.add_ms(250),
                source: "Retry sentence reopened".to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(2),
                at: base.add_ms(200),
                source: "Waiting behind retry.".to_string(),
                translation: None,
                state: EntryState::Translating,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    // Finish #2 and advance clock past #1's original retry time: no retry for #1 is emitted.
    let (job2, id2, seq2, kind2, text2, attempt2, _) = extract_translate(&reopen_actions);
    let after_two = engine.handle(PipelineInput::TranslateResult {
        job_id: job2,
        sentence_id: id2,
        seq: seq2,
        kind: kind2,
        source_text: text2,
        attempt: attempt2,
        outcome: translate_ok("Translated two."),
    });
    assert!(after_two.is_empty());
    clock.advance_ms(1_000);
    assert!(engine.handle(PipelineInput::Tick).is_empty());
}

#[test]
fn pin_pipeline_p2_same_text_reclose_drops_from_closed_queue_without_retranslating() {
    let base = ts_kst(2026, 11, 29, 10, 14, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(cfg, clock, ui.clone(), None, kst(), true, Vec::new())
        .with_languages(en_to_ko_langs());
    engine.start();

    // #1 translated as "Alpha." -> "Alpha-tr."
    let actions = engine.handle(caption_input(1, "Alpha.", Phase::Closed, base.add_ms(100)));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: translate_ok("Alpha-tr."),
    });

    // #2 in flight; #1 re-closed with changed text -> queued; #3 queued behind #1.
    let actions2 = engine.handle(caption_input(2, "Beta.", Phase::Closed, base.add_ms(200)));
    let (job2, id2, seq2, kind2, text2, attempt2, _) = extract_translate(&actions2);
    assert!(engine
        .handle(caption_input(
            1,
            "Alpha revised.",
            Phase::Closed,
            base.add_ms(250)
        ))
        .is_empty());
    assert!(engine
        .handle(caption_input(3, "Gamma.", Phase::Closed, base.add_ms(300)))
        .is_empty());
    assert_eq!(engine.queued_closed_count(), 2);

    // Re-close #1 with original text (ignoring surrounding spaces): drops #1 from queue.
    ui.clear();
    let reclose_actions = engine.handle(caption_input(
        1,
        "  Alpha.  ",
        Phase::Closed,
        base.add_ms(350),
    ));
    assert!(reclose_actions.is_empty());
    assert_eq!(engine.queued_closed_count(), 1);
    assert_eq!(
        ui.updates(),
        vec![UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(1),
            at: base.add_ms(350),
            source: "  Alpha.  ".to_string(),
            translation: Some("Alpha-tr.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        })]
    );

    // Finish #2 -> dispatches #3 (not #1).
    let next_actions = engine.handle(PipelineInput::TranslateResult {
        job_id: job2,
        sentence_id: id2,
        seq: seq2,
        kind: kind2,
        source_text: text2,
        attempt: attempt2,
        outcome: translate_ok("Beta-tr."),
    });
    assert_eq!(
        describe_actions(&next_actions),
        vec![
            "StartTranslate(job_id=3, kind=Closed, id=3, seq=4, attempt=0, text=\"Gamma.\")"
                .to_string()
        ]
    );
}

#[test]
fn pin_pipeline_p2_same_text_reclose_clears_pending_closed_retry_and_dispatches_next() {
    let base = ts_kst(2026, 11, 29, 10, 16, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(en_to_ko_langs());
    engine.start();

    // #1 translated as "Alpha." -> "Alpha-tr."
    let actions = engine.handle(caption_input(1, "Alpha.", Phase::Closed, base.add_ms(100)));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: translate_ok("Alpha-tr."),
    });

    // #1 re-closed with changed text -> dispatched -> fails attempt 0 -> pending_closed_retry.
    let retry_actions = engine.handle(caption_input(
        1,
        "Alpha revised.",
        Phase::Closed,
        base.add_ms(200),
    ));
    let (job2, id2, seq2, kind2, text2, attempt2, _) = extract_translate(&retry_actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job2,
        sentence_id: id2,
        seq: seq2,
        kind: kind2,
        source_text: text2,
        attempt: attempt2,
        outcome: Err(LlmError::Timeout),
    });

    // #2 queued behind #1's pending retry.
    assert!(engine
        .handle(caption_input(2, "Beta.", Phase::Closed, base.add_ms(250)))
        .is_empty());

    // Re-close #1 with original text -> clears pending_closed_retry and dispatches #2 immediately.
    ui.clear();
    let reclose_actions =
        engine.handle(caption_input(1, "Alpha.", Phase::Closed, base.add_ms(300)));
    assert_eq!(
        describe_actions(&reclose_actions),
        vec![
            "StartTranslate(job_id=3, kind=Closed, id=2, seq=3, attempt=0, text=\"Beta.\")"
                .to_string()
        ]
    );
    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(1),
                at: base.add_ms(300),
                source: "Alpha.".to_string(),
                translation: Some("Alpha-tr.".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(2),
                at: base.add_ms(250),
                source: "Beta.".to_string(),
                translation: None,
                state: EntryState::Translating,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    // Complete #2 and advance clock past retry window -> no retry for #1.
    let (job3, id3, seq3, kind3, text3, attempt3, _) = extract_translate(&reclose_actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job3,
        sentence_id: id3,
        seq: seq3,
        kind: kind3,
        source_text: text3,
        attempt: attempt3,
        outcome: translate_ok("Beta-tr."),
    });
    clock.advance_ms(1_000);
    assert!(engine.handle(PipelineInput::Tick).is_empty());
}

#[test]
fn pin_pipeline_p2_skipped_me_drops_from_closed_queue() {
    let dir = TempDir::new("p2-me-queue");
    let base = ts_kst(2026, 11, 29, 10, 18, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let (sys_them, mic_them) = them_activity();
    let meter = Arc::new(ScriptedActivityMeter::new(sys_them, mic_them));
    let store = DataStore::with_offset(dir.path(), "sess-p2-me-queue", kst());

    let cfg = Config {
        partial_translation: false,
        history_enabled: true,
        ..Config::default()
    };

    let mut engine =
        PipelineEngine::new(cfg, clock, ui.clone(), Some(store), kst(), true, Vec::new())
            .with_languages(en_to_ko_langs())
            .with_speaker_attribution(SpeakerAttribution {
                meter: meter.clone(),
                params: SpeakerParams {
                    translate_me: false,
                    ..SpeakerParams::default()
                },
                mic_switch: active_mic_switch(),
            });
    engine.start();

    // #1 in flight; #2 and #3 queued (all judged Them initially).
    let actions1 = engine.handle(caption_input(
        1,
        "Them one.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions1);
    assert!(engine
        .handle(caption_input(
            2,
            "Later judged me.",
            Phase::Closed,
            base.add_ms(200)
        ))
        .is_empty());
    assert!(engine
        .handle(caption_input(
            3,
            "Them three.",
            Phase::Closed,
            base.add_ms(300)
        ))
        .is_empty());
    assert_eq!(engine.queued_closed_count(), 2);

    // Switch the meter to Me and re-deliver #2 to remove it from the closed queue.
    let (sys_me, mic_me) = me_activity();
    meter.set_activities(sys_me, mic_me);
    ui.clear();
    let skip_actions = engine.handle(caption_input(
        2,
        "Later judged me.",
        Phase::Closed,
        base.add_ms(350),
    ));
    assert!(skip_actions.is_empty());
    assert_eq!(engine.queued_closed_count(), 1);
    assert_eq!(
        ui.updates(),
        vec![UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(2),
            at: base.add_ms(350),
            source: "Later judged me.".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: Some(Lang::En),
            speaker_label: None,
        })]
    );

    // Finishing #1 dispatches #3 (not #2).
    let next_actions = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: translate_ok("Them one tr."),
    });
    assert_eq!(
        describe_actions(&next_actions),
        vec![
            "StartTranslate(job_id=2, kind=Closed, id=3, seq=3, attempt=0, text=\"Them three.\")"
                .to_string()
        ]
    );
}

#[test]
fn pin_pipeline_p2_skipped_me_clears_pending_closed_retry_and_dispatches_next() {
    let base = ts_kst(2026, 11, 29, 10, 20, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let (sys_them, mic_them) = them_activity();
    let meter = Arc::new(ScriptedActivityMeter::new(sys_them, mic_them));

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(en_to_ko_langs())
    .with_speaker_attribution(SpeakerAttribution {
        meter: meter.clone(),
        params: SpeakerParams {
            translate_me: false,
            ..SpeakerParams::default()
        },
        mic_switch: active_mic_switch(),
    });
    engine.start();

    // #1 fails attempt 0 -> enters pending_closed_retry.
    let actions1 = engine.handle(caption_input(
        1,
        "Initially them.",
        Phase::Closed,
        base.add_ms(100),
    ));
    let (job1, id1, seq1, kind1, text1, attempt1, _) = extract_translate(&actions1);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job1,
        sentence_id: id1,
        seq: seq1,
        kind: kind1,
        source_text: text1,
        attempt: attempt1,
        outcome: Err(LlmError::Timeout),
    });

    // #2 queued behind #1's pending retry.
    assert!(engine
        .handle(caption_input(
            2,
            "Them two.",
            Phase::Closed,
            base.add_ms(200)
        ))
        .is_empty());

    // Re-evaluate #1 as Me -> clears pending_closed_retry and dispatches #2 immediately.
    let (sys_me, mic_me) = me_activity();
    meter.set_activities(sys_me, mic_me);
    ui.clear();
    let skip_actions = engine.handle(caption_input(
        1,
        "Initially them.",
        Phase::Closed,
        base.add_ms(250),
    ));
    assert_eq!(
        describe_actions(&skip_actions),
        vec![
            "StartTranslate(job_id=2, kind=Closed, id=2, seq=2, attempt=0, text=\"Them two.\")"
                .to_string()
        ]
    );
    assert_eq!(
        ui.updates(),
        vec![
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(1),
                at: base.add_ms(250),
                source: "Initially them.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: Some(Speaker::Me),
                lang: Some(Lang::En),
                speaker_label: None,
            }),
            UiUpdate::EntryUpsert(LogEntry {
                id: SentenceId(2),
                at: base.add_ms(200),
                source: "Them two.".to_string(),
                translation: None,
                state: EntryState::Translating,
                speaker: Some(Speaker::Them),
                lang: Some(Lang::En),
                speaker_label: None,
            }),
        ]
    );

    // Finish #2 and advance clock past retry window -> no retry for #1.
    let (job2, id2, seq2, kind2, text2, attempt2, _) = extract_translate(&skip_actions);
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: job2,
        sentence_id: id2,
        seq: seq2,
        kind: kind2,
        source_text: text2,
        attempt: attempt2,
        outcome: translate_ok("Them two tr."),
    });
    clock.advance_ms(1_000);
    assert!(engine.handle(PipelineInput::Tick).is_empty());
}

// ---------------------------------------------------------------------------
// P-P3: Job ID allocator across all 6 notes dispatch sites (E-3)
// ---------------------------------------------------------------------------

#[test]
fn pin_pipeline_p3_job_ids_keynotes_summary_brief_superseded_and_clear_live() {
    let base = ts_kst(2026, 11, 29, 11, 0, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());
    let settings = notes_settings(true, true, true);

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        notes_interval_s: 30,
        ..Config::default()
    };

    // Use same_language so closed captions do not consume translation job IDs.
    let mut engine = PipelineEngine::new(cfg, clock.clone(), ui, None, kst(), true, Vec::new())
        .with_languages(same_lang_en())
        .with_note_sink(note_sink)
        .with_notes_settings(settings.clone());
    engine.start();

    // Feed KEYNOTE_MIN_NEW_LINES closed sentences, then advance interval -> site 4 (maybe_dispatch_notes_keynotes).
    for i in 1..=(KEYNOTE_MIN_NEW_LINES as u64) {
        let a = engine.handle(caption_input(
            i,
            &format!("Note line {i}."),
            Phase::Closed,
            base.add_ms((i as i64) * 100),
        ));
        assert!(a.is_empty());
    }
    clock.advance_ms(30_000);
    let keynote_actions = engine.handle(PipelineInput::Tick);
    assert_eq!(
        describe_actions(&keynote_actions),
        vec!["StartKeynotes(job_id=1, note_id=20261129-110000, batch_end_seq=5)".to_string()]
    );
    let (k_job, note1_id, k_seq, k_at) = extract_keynotes(&keynote_actions);
    let _ = engine.handle(PipelineInput::KeynotesResult {
        job_id: k_job,
        note_id: note1_id.clone(),
        batch_end_seq: k_seq,
        last_line_at: k_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["First point".to_string()],
            usage: sample_usage(),
        }),
    });

    // Site 2 (on_request_summary): emits StartSummary job_id=2.
    let sum1_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    assert_eq!(
        describe_actions(&sum1_actions),
        vec![
            "StartSummary(job_id=2, note_id=20261129-110000, auto=false, title=\"RTT 2026-11-29 11:00\")"
                .to_string()
        ]
    );
    let (sum1_job, sum1_note, sum1_auto, sum1_title) = extract_summary(&sum1_actions);

    // Site 5 (on_summary_result): emits StartBrief job_id=3.
    let brief1_actions = engine.handle(PipelineInput::SummaryResult {
        job_id: sum1_job,
        note_id: sum1_note,
        auto: sum1_auto,
        title: sum1_title,
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nFirst summary.".to_string(),
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        describe_actions(&brief1_actions),
        vec!["StartBrief(job_id=3, note_id=20261129-110000)".to_string()]
    );
    let (brief1_job, brief1_note) = extract_brief(&brief1_actions);

    // While brief1 (job_id=3) is still in flight, request a second summary -> job_id=4.
    let sum2_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    assert_eq!(
        describe_actions(&sum2_actions),
        vec![
            "StartSummary(job_id=4, note_id=20261129-110000, auto=false, title=\"RTT 2026-11-29 11:00\")"
                .to_string()
        ]
    );
    let (sum2_job, sum2_note, sum2_auto, sum2_title) = extract_summary(&sum2_actions);

    // Finishing summary #2 supersedes in-flight brief1 and queues pending_brief (no action yet).
    let supersede_actions = engine.handle(PipelineInput::SummaryResult {
        job_id: sum2_job,
        note_id: sum2_note,
        auto: sum2_auto,
        title: sum2_title,
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nSecond summary.".to_string(),
            usage: sample_usage(),
        }),
    });
    assert!(supersede_actions.is_empty());

    // Site 6 (on_brief_result): completing superseded brief1 dispatches pending_brief with job_id=5.
    let brief2_actions = engine.handle(PipelineInput::BriefResult {
        job_id: brief1_job,
        note_id: brief1_note,
        outcome: Ok(BriefOutput::default()),
    });
    assert_eq!(
        describe_actions(&brief2_actions),
        vec!["StartBrief(job_id=5, note_id=20261129-110000)".to_string()]
    );
    let (brief2_job, brief2_note) = extract_brief(&brief2_actions);
    let _ = engine.handle(PipelineInput::BriefResult {
        job_id: brief2_job,
        note_id: brief2_note,
        outcome: Ok(BriefOutput::default()),
    });

    // Clear note 1 (already has summary, so no auto-summary action).
    let clear1_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(100),
    }));
    assert!(clear1_actions.is_empty());

    // Start a fresh note segment with AUTO_SUMMARY_MIN_LINES closed lines (disable auto keynotes
    // so only ClearLive allocates the next job ID).
    settings.set_enabled(false);
    clock.advance_ms(60_000);
    let seg2_base = clock.now();
    for offset in 0..(AUTO_SUMMARY_MIN_LINES as u64) {
        let a = engine.handle(caption_input(
            100 + offset,
            &format!("Segment two line {offset}."),
            Phase::Closed,
            seg2_base.add_ms((offset as i64) * 100),
        ));
        assert!(a.is_empty());
    }

    // Site 1 (on_clear_live): emits auto StartSummary job_id=6.
    let clear2_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(200),
    }));
    assert_eq!(
        describe_actions(&clear2_actions),
        vec![
            "StartSummary(job_id=6, note_id=20261129-110130, auto=true, title=\"RTT 2026-11-29 11:01\")"
                .to_string()
        ]
    );
}

#[test]
fn pin_pipeline_p3_job_id_note_lines_loaded_and_resumed_summary() {
    // Subcase A: history_enabled=true -> RequestSummary emits LoadNoteLines, then
    // NoteLinesLoaded (site 3) allocates job_id=1 and SummaryResult (site 5) allocates job_id=2.
    {
        let dir = TempDir::new("p3-resume-loaded");
        let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
        let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
        let prev = seed_previous_note(dir.path(), note_start);

        let clock = Arc::new(ManualClock::new(run_start));
        let ui = Arc::new(RecordingUiSink::new());
        let note_sink = Arc::new(RecordingNoteSink::new());
        let store = DataStore::with_offset(dir.path(), "sess-p3-resume", kst());

        let cfg = Config {
            partial_translation: false,
            history_enabled: true,
            ..Config::default()
        };

        let mut engine = PipelineEngine::new(cfg, clock, ui, Some(store), kst(), true, Vec::new())
            .with_languages(same_lang_en())
            .with_note_sink(note_sink)
            .with_notes_settings(notes_settings(true, false, true));
        engine.start();

        let load_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
        assert_eq!(
            describe_actions(&load_actions),
            vec![format!(
                "LoadNoteLines(note_id=20261129-140000, from={}, to={})",
                note_start.as_millis(),
                run_start.as_millis()
            )]
        );

        let sum_actions = engine.handle(PipelineInput::NoteLinesLoaded {
            note_id: prev.id.clone(),
            result: Ok(vec![LogEntry {
                id: SentenceId(1),
                at: note_start.add_ms(5_000),
                source: "Loaded historical line.".to_string(),
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: Some(Lang::En),
                speaker_label: None,
            }]),
        });
        assert_eq!(
            describe_actions(&sum_actions),
            vec![
                "StartSummary(job_id=1, note_id=20261129-140000, auto=false, title=\"RTT 2026-11-29 14:00\")"
                    .to_string()
            ]
        );
        let (sum_job, sum_note, sum_auto, sum_title) = extract_summary(&sum_actions);

        let brief_actions = engine.handle(PipelineInput::SummaryResult {
            job_id: sum_job,
            note_id: sum_note,
            auto: sum_auto,
            title: sum_title,
            outcome: Ok(SummaryOutput {
                markdown: "## Overview\nResumed summary.".to_string(),
                usage: sample_usage(),
            }),
        });
        assert_eq!(
            describe_actions(&brief_actions),
            vec!["StartBrief(job_id=2, note_id=20261129-140000)".to_string()]
        );
    }

    // Subcase B: history_enabled=false with seeded previous note + 1 current-run line ->
    // RequestSummary (site 2) directly allocates job_id=1.
    {
        let dir = TempDir::new("p3-resume-direct");
        let note_start = ts_kst(2026, 11, 29, 14, 0, 0, 0);
        let run_start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
        let _prev = seed_previous_note(dir.path(), note_start);

        let clock = Arc::new(ManualClock::new(run_start));
        let ui = Arc::new(RecordingUiSink::new());
        let note_sink = Arc::new(RecordingNoteSink::new());
        let store = DataStore::with_offset(dir.path(), "sess-p3-resume-direct", kst());

        let cfg = Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        };

        let mut engine = PipelineEngine::new(cfg, clock, ui, Some(store), kst(), true, Vec::new())
            .with_languages(same_lang_en())
            .with_note_sink(note_sink)
            .with_notes_settings(notes_settings(true, false, false));
        engine.start();

        assert!(engine
            .handle(caption_input(
                1,
                "Current run caption for resumed note.",
                Phase::Closed,
                run_start.add_ms(100),
            ))
            .is_empty());

        let sum_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
        assert_eq!(
            describe_actions(&sum_actions),
            vec![
                "StartSummary(job_id=1, note_id=20261129-140000, auto=false, title=\"RTT 2026-11-29 14:00\")"
                    .to_string()
            ]
        );
    }
}

// ---------------------------------------------------------------------------
// P-P4: Ended-note late results x 4 outcomes = 12 cases (N-1)
// ---------------------------------------------------------------------------

struct EndingKeynotesHarness {
    engine: PipelineEngine,
    ui: Arc<RecordingUiSink>,
    note_sink: Arc<RecordingNoteSink>,
    job_id: u64,
    note_id: NoteId,
    batch_end_seq: u64,
    last_line_at: Timestamp,
    started_at: Timestamp,
}

fn setup_ending_keynotes() -> EndingKeynotesHarness {
    let base = ts_kst(2026, 11, 29, 12, 0, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        notes_interval_s: 30,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(same_lang_en())
    .with_note_sink(note_sink.clone())
    .with_notes_settings(notes_settings(true, false, false));
    engine.start();

    let started_at = base.add_ms(100);
    for i in 1..=(KEYNOTE_MIN_NEW_LINES as u64) {
        let a = engine.handle(caption_input(
            i,
            &format!("Keynote line {i}."),
            Phase::Closed,
            base.add_ms((i as i64) * 100),
        ));
        assert!(a.is_empty());
    }
    clock.advance_ms(30_000);
    let actions = engine.handle(PipelineInput::Tick);
    let (job_id, note_id, batch_end_seq, last_line_at) = extract_keynotes(&actions);

    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(100),
    }));
    assert!(clear_actions.is_empty());

    ui.clear();
    note_sink.clear();
    clear_thread_logs();

    EndingKeynotesHarness {
        engine,
        ui,
        note_sink,
        job_id,
        note_id,
        batch_end_seq,
        last_line_at,
        started_at,
    }
}

#[test]
fn pin_pipeline_p4_ending_keynotes_ok() {
    let mut h = setup_ending_keynotes();
    let actions = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.job_id,
        note_id: h.note_id.clone(),
        batch_end_seq: h.batch_end_seq,
        last_line_at: h.last_line_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["Late ended keynote".to_string()],
            usage: sample_usage(),
        }),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![
            NoteEvent::Started {
                id: NoteId("20261129-120000".to_string()),
                title: "RTT 2026-11-29 12:00".to_string(),
                started_at: h.started_at,
            },
            NoteEvent::Keynotes {
                id: NoteId("20261129-120000".to_string()),
                items: vec![Keynote {
                    at: h.last_line_at,
                    text: "Late ended keynote".to_string(),
                    kind: KeynoteKind::Auto,
                }],
            },
            NoteEvent::Ended {
                id: NoteId("20261129-120000".to_string()),
            },
        ]
    );
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert!(h.engine.cost_meter().today_usd() > 0.0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_keynotes_cancelled() {
    let mut h = setup_ending_keynotes();
    let actions = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.job_id,
        note_id: h.note_id,
        batch_end_seq: h.batch_end_seq,
        last_line_at: h.last_line_at,
        outcome: Err(LlmError::Cancelled),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_keynotes_missing_key() {
    let mut h = setup_ending_keynotes();
    let actions = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.job_id,
        note_id: h.note_id,
        batch_end_seq: h.batch_end_seq,
        last_line_at: h.last_line_at,
        outcome: Err(LlmError::MissingKey),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert_eq!(
        h.ui.updates(),
        vec![UiUpdate::Notice(MISSING_KEY_NOTICE.to_string())]
    );
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_keynotes_error() {
    let mut h = setup_ending_keynotes();
    let actions = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.job_id,
        note_id: h.note_id,
        batch_end_seq: h.batch_end_seq,
        last_line_at: h.last_line_at,
        outcome: Err(LlmError::Timeout),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 1);
    assert_eq!(
        take_thread_logs(),
        vec![CapturedLog {
            level: Level::Warn,
            target: "rtt_pipeline::notes".to_string(),
            message: "late keynotes update for ended note failed: LLM request timed out"
                .to_string(),
        }]
    );
}

struct EndingSummaryHarness {
    engine: PipelineEngine,
    clock: Arc<ManualClock>,
    ui: Arc<RecordingUiSink>,
    note_sink: Arc<RecordingNoteSink>,
    job_id: u64,
    note_id: NoteId,
    auto: bool,
    title: String,
    started_at: Timestamp,
}

fn setup_ending_summary() -> EndingSummaryHarness {
    let base = ts_kst(2026, 11, 29, 12, 10, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(same_lang_en())
    .with_note_sink(note_sink.clone())
    .with_notes_settings(notes_settings(false, true, false));
    engine.start();

    let started_at = base.add_ms(100);
    for i in 1..=(AUTO_SUMMARY_MIN_LINES as u64) {
        let a = engine.handle(caption_input(
            i,
            &format!("Summary line {i}."),
            Phase::Closed,
            base.add_ms((i as i64) * 100),
        ));
        assert!(a.is_empty());
    }

    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(100),
    }));
    let (job_id, note_id, auto, title) = extract_summary(&clear_actions);
    assert!(auto);

    ui.clear();
    note_sink.clear();
    clear_thread_logs();

    EndingSummaryHarness {
        engine,
        clock,
        ui,
        note_sink,
        job_id,
        note_id,
        auto,
        title,
        started_at,
    }
}

#[test]
fn pin_pipeline_p4_ending_summary_ok() {
    let mut h = setup_ending_summary();
    let now = h.clock.now();
    let actions = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.job_id,
        note_id: h.note_id,
        auto: h.auto,
        title: h.title,
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nEnded summary.".to_string(),
            usage: sample_usage(),
        }),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![
            NoteEvent::Started {
                id: NoteId("20261129-121000".to_string()),
                title: "RTT 2026-11-29 12:10".to_string(),
                started_at: h.started_at,
            },
            NoteEvent::Summary {
                id: NoteId("20261129-121000".to_string()),
                at: now,
                markdown: "## Overview\nEnded summary.".to_string(),
            },
            NoteEvent::Ended {
                id: NoteId("20261129-121000".to_string()),
            },
        ]
    );
    assert_eq!(
        h.ui.updates(),
        vec![UiUpdate::Notice(
            "Summary saved: RTT 2026-11-29 12:10".to_string()
        )]
    );
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert!(h.engine.cost_meter().today_usd() > 0.0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_summary_cancelled() {
    let mut h = setup_ending_summary();
    let actions = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.job_id,
        note_id: h.note_id,
        auto: h.auto,
        title: h.title,
        outcome: Err(LlmError::Cancelled),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_summary_missing_key() {
    let mut h = setup_ending_summary();
    let actions = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.job_id,
        note_id: h.note_id,
        auto: h.auto,
        title: h.title,
        outcome: Err(LlmError::MissingKey),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert_eq!(
        h.ui.updates(),
        vec![UiUpdate::Notice(MISSING_KEY_NOTICE.to_string())]
    );
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_summary_error() {
    let mut h = setup_ending_summary();
    let actions = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.job_id,
        note_id: h.note_id,
        auto: h.auto,
        title: h.title,
        outcome: Err(LlmError::Timeout),
    });
    assert!(actions.is_empty());
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 1);
    assert_eq!(
        take_thread_logs(),
        vec![CapturedLog {
            level: Level::Warn,
            target: "rtt_pipeline::notes".to_string(),
            message: "summary for ended note failed: LLM request timed out".to_string(),
        }]
    );
}

struct EndingBriefHarness {
    engine: PipelineEngine,
    clock: Arc<ManualClock>,
    ui: Arc<RecordingUiSink>,
    note_sink: Arc<RecordingNoteSink>,
    job_id: u64,
    note_id: NoteId,
}

fn setup_ending_brief() -> EndingBriefHarness {
    let base = ts_kst(2026, 11, 29, 12, 20, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(same_lang_en())
    .with_note_sink(note_sink.clone())
    .with_notes_settings(notes_settings(false, false, true));
    engine.start();

    assert!(engine
        .handle(caption_input(
            1,
            "Decide to ship on Friday.",
            Phase::Closed,
            base.add_ms(100),
        ))
        .is_empty());
    let sum_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    let (sum_job, sum_note, sum_auto, sum_title) = extract_summary(&sum_actions);
    let brief_actions = engine.handle(PipelineInput::SummaryResult {
        job_id: sum_job,
        note_id: sum_note,
        auto: sum_auto,
        title: sum_title,
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nShip Friday.".to_string(),
            usage: sample_usage(),
        }),
    });
    let (job_id, note_id) = extract_brief(&brief_actions);

    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(100),
    }));
    assert!(clear_actions.is_empty());

    ui.clear();
    note_sink.clear();
    clear_thread_logs();

    EndingBriefHarness {
        engine,
        clock,
        ui,
        note_sink,
        job_id,
        note_id,
    }
}

#[test]
fn pin_pipeline_p4_ending_brief_ok() {
    let mut h = setup_ending_brief();
    let now = h.clock.now();
    let brief = BriefOutput {
        decisions: vec!["Ship on Friday".to_string()],
        actions: vec![ActionItem {
            task: "Tag release".to_string(),
            owner: Some("Alex".to_string()),
            due: None,
        }],
        questions: Vec::new(),
    };
    let actions = h.engine.handle(PipelineInput::BriefResult {
        job_id: h.job_id,
        note_id: h.note_id,
        outcome: Ok(brief.clone()),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![
            NoteEvent::Brief {
                id: NoteId("20261129-122000".to_string()),
                at: now,
                brief,
            },
            NoteEvent::Ended {
                id: NoteId("20261129-122000".to_string()),
            },
        ]
    );
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_brief_cancelled() {
    let mut h = setup_ending_brief();
    let actions = h.engine.handle(PipelineInput::BriefResult {
        job_id: h.job_id,
        note_id: h.note_id,
        outcome: Err(LlmError::Cancelled),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![NoteEvent::Ended {
            id: NoteId("20261129-122000".to_string()),
        }]
    );
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_brief_missing_key() {
    let mut h = setup_ending_brief();
    let actions = h.engine.handle(PipelineInput::BriefResult {
        job_id: h.job_id,
        note_id: h.note_id,
        outcome: Err(LlmError::MissingKey),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![NoteEvent::Ended {
            id: NoteId("20261129-122000".to_string()),
        }]
    );
    assert_eq!(
        h.ui.updates(),
        vec![UiUpdate::Notice(MISSING_KEY_NOTICE.to_string())]
    );
    assert_eq!(h.engine.cost_meter().errors(), 0);
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p4_ending_brief_error() {
    let mut h = setup_ending_brief();
    let actions = h.engine.handle(PipelineInput::BriefResult {
        job_id: h.job_id,
        note_id: h.note_id,
        outcome: Err(LlmError::Timeout),
    });
    assert!(actions.is_empty());
    assert_eq!(
        h.note_sink.events(),
        vec![NoteEvent::Ended {
            id: NoteId("20261129-122000".to_string()),
        }]
    );
    assert!(h.ui.updates().is_empty());
    assert_eq!(h.engine.cost_meter().errors(), 1);
    assert_eq!(
        take_thread_logs(),
        vec![CapturedLog {
            level: Level::Warn,
            target: "rtt_pipeline::notes".to_string(),
            message: "brief for ended note failed: LLM request timed out".to_string(),
        }]
    );
}

// ---------------------------------------------------------------------------
// P-P5: Ending note with 2 pending jobs settles only on the 2nd result (N-2)
// ---------------------------------------------------------------------------

struct TwoJobKeynotesAndSummaryHarness {
    engine: PipelineEngine,
    clock: Arc<ManualClock>,
    ui: Arc<RecordingUiSink>,
    note_sink: Arc<RecordingNoteSink>,
    note_id: NoteId,
    k_job: u64,
    k_seq: u64,
    k_at: Timestamp,
    s_job: u64,
    s_auto: bool,
    s_title: String,
}

fn setup_ending_keynotes_and_summary() -> TwoJobKeynotesAndSummaryHarness {
    let base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        notes_interval_s: 30,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(same_lang_en())
    .with_note_sink(note_sink.clone())
    .with_notes_settings(notes_settings(true, true, false));
    engine.start();

    // Feed AUTO_SUMMARY_MIN_LINES closed lines; add a memo so Started is already emitted.
    for i in 1..=(AUTO_SUMMARY_MIN_LINES as u64) {
        let a = engine.handle(caption_input(
            i,
            &format!("Two-job line {i}."),
            Phase::Closed,
            base.add_ms((i as i64) * 100),
        ));
        assert!(a.is_empty());
    }
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at: base.add_ms(2_100),
        text: "Initial memo".to_string(),
    }));

    // Trigger keynotes in flight.
    clock.advance_ms(30_000);
    let k_actions = engine.handle(PipelineInput::Tick);
    let (k_job, note_id, k_seq, k_at) = extract_keynotes(&k_actions);

    // ClearLive triggers auto summary in flight while keynotes is still in flight -> 2 pending jobs.
    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(100),
    }));
    let (s_job, s_note_id, s_auto, s_title) = extract_summary(&clear_actions);
    assert_eq!(s_note_id, note_id);
    assert!(s_auto);

    ui.clear();
    note_sink.clear();
    clear_thread_logs();

    TwoJobKeynotesAndSummaryHarness {
        engine,
        clock,
        ui,
        note_sink,
        note_id,
        k_job,
        k_seq,
        k_at,
        s_job,
        s_auto,
        s_title,
    }
}

#[test]
fn pin_pipeline_p5_ending_settles_only_after_second_job_keynotes_then_summary() {
    let mut h = setup_ending_keynotes_and_summary();
    let now = h.clock.now();

    // 1st result (keynotes): emits Keynotes, NO Ended yet.
    let _ = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.k_job,
        note_id: h.note_id.clone(),
        batch_end_seq: h.k_seq,
        last_line_at: h.k_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["First finished".to_string()],
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        h.note_sink.events(),
        vec![NoteEvent::Keynotes {
            id: NoteId("20261129-130000".to_string()),
            items: vec![Keynote {
                at: h.k_at,
                text: "First finished".to_string(),
                kind: KeynoteKind::Auto,
            }],
        }]
    );

    // 2nd result (summary): emits Summary THEN Ended, and removes ending entry.
    h.note_sink.clear();
    let _ = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.s_job,
        note_id: h.note_id.clone(),
        auto: h.s_auto,
        title: h.s_title.clone(),
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nSecond finished.".to_string(),
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        h.note_sink.events(),
        vec![
            NoteEvent::Summary {
                id: NoteId("20261129-130000".to_string()),
                at: now,
                markdown: "## Overview\nSecond finished.".to_string(),
            },
            NoteEvent::Ended {
                id: NoteId("20261129-130000".to_string()),
            },
        ]
    );

    // Subsequent results for the same ended note are ignored.
    h.note_sink.clear();
    h.ui.clear();
    clear_thread_logs();
    let _ = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.s_job,
        note_id: h.note_id.clone(),
        auto: h.s_auto,
        title: h.s_title,
        outcome: Ok(SummaryOutput {
            markdown: "## Ignored".to_string(),
            usage: sample_usage(),
        }),
    });
    let _ = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.k_job,
        note_id: h.note_id,
        batch_end_seq: h.k_seq,
        last_line_at: h.k_at,
        outcome: Err(LlmError::Timeout),
    });
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p5_ending_settles_only_after_second_job_summary_then_keynotes() {
    let mut h = setup_ending_keynotes_and_summary();
    let now = h.clock.now();

    // 1st result (summary): emits Summary, NO Ended yet.
    let _ = h.engine.handle(PipelineInput::SummaryResult {
        job_id: h.s_job,
        note_id: h.note_id.clone(),
        auto: h.s_auto,
        title: h.s_title.clone(),
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nSummary first.".to_string(),
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        h.note_sink.events(),
        vec![NoteEvent::Summary {
            id: NoteId("20261129-130000".to_string()),
            at: now,
            markdown: "## Overview\nSummary first.".to_string(),
        }]
    );

    // 2nd result (keynotes): emits Keynotes THEN Ended, and removes ending entry.
    h.note_sink.clear();
    let _ = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.k_job,
        note_id: h.note_id.clone(),
        batch_end_seq: h.k_seq,
        last_line_at: h.k_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["Keynotes second".to_string()],
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        h.note_sink.events(),
        vec![
            NoteEvent::Keynotes {
                id: NoteId("20261129-130000".to_string()),
                items: vec![Keynote {
                    at: h.k_at,
                    text: "Keynotes second".to_string(),
                    kind: KeynoteKind::Auto,
                }],
            },
            NoteEvent::Ended {
                id: NoteId("20261129-130000".to_string()),
            },
        ]
    );

    // Subsequent result for the same ended note is ignored.
    h.note_sink.clear();
    h.ui.clear();
    clear_thread_logs();
    let _ = h.engine.handle(PipelineInput::KeynotesResult {
        job_id: h.k_job,
        note_id: h.note_id,
        batch_end_seq: h.k_seq,
        last_line_at: h.k_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["Should be ignored".to_string()],
            usage: sample_usage(),
        }),
    });
    assert!(h.note_sink.events().is_empty());
    assert!(h.ui.updates().is_empty());
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

#[test]
fn pin_pipeline_p5_ending_settles_only_after_second_job_keynotes_then_brief() {
    let base = ts_kst(2026, 11, 29, 13, 10, 0, 0);
    let clock = Arc::new(ManualClock::new(base));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::new());

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        notes_interval_s: 30,
        ..Config::default()
    };

    let mut engine = PipelineEngine::new(
        cfg,
        clock.clone(),
        ui.clone(),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_languages(same_lang_en())
    .with_note_sink(note_sink.clone())
    .with_notes_settings(notes_settings(true, false, true));
    engine.start();

    for i in 1..=(KEYNOTE_MIN_NEW_LINES as u64) {
        assert!(engine
            .handle(caption_input(
                i,
                &format!("Brief two-job line {i}."),
                Phase::Closed,
                base.add_ms((i as i64) * 100),
            ))
            .is_empty());
    }

    // Start keynotes in flight.
    clock.advance_ms(30_000);
    let k_actions = engine.handle(PipelineInput::Tick);
    let (k_job, note_id, k_seq, k_at) = extract_keynotes(&k_actions);

    // Run summary -> completes and starts brief in flight while keynotes is still in flight.
    let s_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    let (s_job, s_note, s_auto, s_title) = extract_summary(&s_actions);
    let b_actions = engine.handle(PipelineInput::SummaryResult {
        job_id: s_job,
        note_id: s_note,
        auto: s_auto,
        title: s_title,
        outcome: Ok(SummaryOutput {
            markdown: "## Overview\nDecision made.".to_string(),
            usage: sample_usage(),
        }),
    });
    let (b_job, b_note) = extract_brief(&b_actions);
    assert_eq!(b_note, note_id);

    // ClearLive moves note into self.ending with 2 pending jobs: in_flight_keynotes + in_flight_brief.
    assert!(engine
        .handle(PipelineInput::Ui(UiCommand::ClearLive {
            keep_from: SentenceId(100),
        }))
        .is_empty());

    ui.clear();
    note_sink.clear();
    clear_thread_logs();

    // 1st result (keynotes): emits Keynotes, NO Ended yet.
    let _ = engine.handle(PipelineInput::KeynotesResult {
        job_id: k_job,
        note_id: note_id.clone(),
        batch_end_seq: k_seq,
        last_line_at: k_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["Keynote before brief".to_string()],
            usage: sample_usage(),
        }),
    });
    assert_eq!(
        note_sink.events(),
        vec![NoteEvent::Keynotes {
            id: NoteId("20261129-131000".to_string()),
            items: vec![Keynote {
                at: k_at,
                text: "Keynote before brief".to_string(),
                kind: KeynoteKind::Auto,
            }],
        }]
    );

    // 2nd result (brief): emits Brief THEN Ended, and removes ending entry.
    note_sink.clear();
    let now = clock.now();
    let brief = BriefOutput {
        decisions: vec!["Use helper".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    };
    let _ = engine.handle(PipelineInput::BriefResult {
        job_id: b_job,
        note_id: note_id.clone(),
        outcome: Ok(brief.clone()),
    });
    assert_eq!(
        note_sink.events(),
        vec![
            NoteEvent::Brief {
                id: NoteId("20261129-131000".to_string()),
                at: now,
                brief: brief.clone(),
            },
            NoteEvent::Ended {
                id: NoteId("20261129-131000".to_string()),
            },
        ]
    );

    // Subsequent brief result for the same ended note is ignored.
    note_sink.clear();
    ui.clear();
    clear_thread_logs();
    let _ = engine.handle(PipelineInput::BriefResult {
        job_id: b_job,
        note_id,
        outcome: Ok(brief),
    });
    assert!(note_sink.events().is_empty());
    assert!(ui.updates().is_empty());
    assert_eq!(take_thread_logs(), Vec::<CapturedLog>::new());
}

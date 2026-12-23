//! M1-T4: Active Context Card and prompt-context wiring (`docs/m1-context-plan.md` M1-C4).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{
    CaptionEvent, ComposeId, Config, GlossaryEntry, Keynote, KeynoteKind, KeynoteOutput, LlmError,
    NoteId, NotesExport, NotesSettings, Phase, PromptContext, SentenceId, SentenceUpdate,
    SharedNotesSettings, Timestamp, TranslateOutput, UiCommand, Usage,
};
use rtt_notes::{save_note, NoteRecord};
use rtt_pipeline::{PipelineAction, PipelineEngine, PipelineInput, TranslateKind};
use rtt_store::{parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{ManualClock, RecordingUiSink};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-context-{prefix}-{}-{seq}",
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

fn glossary() -> Vec<GlossaryEntry> {
    vec![
        GlossaryEntry {
            term: "Stackbite".to_string(),
            aliases: vec!["stack byte".to_string()],
            note: Some("multi-agent workspace".to_string()),
        },
        GlossaryEntry {
            term: "RTT".to_string(),
            aliases: Vec::new(),
            note: None,
        },
    ]
}

fn make_engine(
    context_hint: &str,
    glossary: Vec<GlossaryEntry>,
    clock: Arc<ManualClock>,
    store: Option<DataStore>,
) -> PipelineEngine {
    let mut engine = PipelineEngine::new(
        Config {
            context_hint: context_hint.to_string(),
            partial_translation: true,
            ..Config::default()
        },
        clock,
        Arc::new(RecordingUiSink::new()),
        store,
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
    }))
    .with_glossary(glossary);
    engine.start();
    engine
}

fn ctx(topic: Option<&str>, notes: &[&str], glossary: Vec<GlossaryEntry>) -> Option<PromptContext> {
    Some(PromptContext {
        topic: topic.map(str::to_string),
        notes: notes.iter().map(|n| (*n).to_string()).collect(),
        glossary,
        background: Vec::new(),
    })
}

fn translated(text: &str) -> TranslateOutput {
    TranslateOutput {
        text: text.to_string(),
        usage: Usage::default(),
        latency_ms: 1,
    }
}

/// Sends one caption update, completes the translation it dispatches, and returns that
/// request's `prompt_context`.
fn translate(
    engine: &mut PipelineEngine,
    id: u64,
    text: &str,
    phase: Phase,
    at: Timestamp,
) -> Option<PromptContext> {
    let expected_kind = match phase {
        Phase::Open => TranslateKind::Partial,
        Phase::Closed => TranslateKind::Closed,
    };
    let actions = engine.handle(PipelineInput::Caption(CaptionEvent::Sentence(
        SentenceUpdate {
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
        },
    )));
    let (job_id, kind, seq, request) = actions
        .into_iter()
        .find_map(|a| match a {
            PipelineAction::StartTranslate {
                job_id,
                kind,
                seq,
                request,
                ..
            } if kind == expected_kind => Some((job_id, kind, seq, request)),
            _ => None,
        })
        .expect("translation dispatched");
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id,
        sentence_id: request.id,
        seq,
        kind,
        source_text: request.text.clone(),
        attempt: 0,
        outcome: Ok(translated("ok")),
    });
    request.prompt_context
}

fn closed(engine: &mut PipelineEngine, id: u64, at: Timestamp) -> Option<PromptContext> {
    translate(
        engine,
        id,
        &format!("Closed caption number {id}."),
        Phase::Closed,
        at,
    )
}

/// Dispatches a partial translation for a new sentence, then closes it.
fn partial(engine: &mut PipelineEngine, id: u64, at: Timestamp) -> Option<PromptContext> {
    let text = format!("Partial caption number {id} still growing");
    let ctx = translate(engine, id, &text, Phase::Open, at);
    let _ = translate(engine, id, &text, Phase::Closed, at);
    ctx
}

fn reply(engine: &mut PipelineEngine) -> Option<PromptContext> {
    let actions = engine.handle(PipelineInput::Ui(UiCommand::RequestReply));
    let (job_id, request) = actions
        .into_iter()
        .find_map(|a| match a {
            PipelineAction::StartReply {
                job_id, request, ..
            } => Some((job_id, request)),
            _ => None,
        })
        .expect("reply dispatched");
    let _ = engine.handle(PipelineInput::ReplyResult {
        job_id,
        outcome: Err(LlmError::Timeout),
    });
    request.prompt_context
}

fn compose(engine: &mut PipelineEngine, id: u64) -> Option<PromptContext> {
    let actions = engine.handle(PipelineInput::Ui(UiCommand::Compose {
        id: ComposeId(id),
        text: format!("Say line {id}"),
    }));
    let (job_id, compose_id, request) = actions
        .into_iter()
        .find_map(|a| match a {
            PipelineAction::StartCompose {
                job_id,
                compose_id,
                request,
                ..
            } => Some((job_id, compose_id, request)),
            _ => None,
        })
        .expect("compose dispatched");
    let _ = engine.handle(PipelineInput::ComposeResult {
        job_id,
        compose_id,
        attempt: 0,
        outcome: Ok(translated("said")),
    });
    request.prompt_context
}

fn add_memo(engine: &mut PipelineEngine, at: Timestamp, text: &str) {
    let _ = engine.handle(PipelineInput::Ui(UiCommand::AddMemo {
        at,
        text: text.to_string(),
    }));
}

fn add_pin(engine: &mut PipelineEngine, at: Timestamp, text: &str) {
    let _ = engine.handle(PipelineInput::Ui(UiCommand::PinKeynote {
        at,
        text: text.to_string(),
    }));
}

fn seed_previous_note(dir: &Path, started_at: Timestamp) -> NoteRecord {
    let item = |sec: i64, text: &str, kind: KeynoteKind| Keynote {
        at: started_at.add_ms(sec * 1_000),
        text: text.to_string(),
        kind,
    };
    let mut rec = NoteRecord::new(
        NoteId("20261129-140000".to_string()),
        "RTT 2026-11-29 14:00".to_string(),
        started_at,
        NotesExport::Off,
    );
    rec.push_keynotes(vec![
        item(10, "Prev 1", KeynoteKind::Auto),
        item(20, "Prev 2", KeynoteKind::Auto),
        item(30, "Prev 3", KeynoteKind::Memo),
        item(35, "  ", KeynoteKind::Auto),
    ]);
    rec.push_summary(
        started_at.add_ms(40_000),
        "## Overview\nEarlier.".to_string(),
    );
    rec.push_keynotes(vec![
        item(50, "Prev 4", KeynoteKind::Pinned),
        item(60, "Prev 5", KeynoteKind::Auto),
        item(70, "Prev 6", KeynoteKind::Auto),
        item(80, "Prev 7", KeynoteKind::Memo),
        item(90, "Prev 8", KeynoteKind::Auto),
    ]);
    rec.ended = true;
    save_note(dir, &rec, kst()).expect("save previous note");
    rec
}

#[test]
fn prompt_context_is_none_when_topic_notes_and_glossary_are_empty() {
    let start = ts_kst(2026, 12, 2, 10, 0, 0);
    let clock = Arc::new(ManualClock::new(start));
    let mut engine = make_engine("   ", Vec::new(), clock, None);

    assert_eq!(partial(&mut engine, 1, start), None);
    assert_eq!(closed(&mut engine, 2, start), None);
    assert_eq!(reply(&mut engine), None);
    assert_eq!(compose(&mut engine, 1), None);
}

#[test]
fn active_note_items_feed_last_ten_into_every_live_request_and_follow_edits() {
    let start = ts_kst(2026, 12, 2, 10, 0, 0);
    let clock = Arc::new(ManualClock::new(start));
    let mut engine = make_engine("  Quarterly planning  ", glossary(), clock.clone(), None);
    let topic = Some("Quarterly planning");

    // Topic and glossary flow before the note has any items.
    assert_eq!(closed(&mut engine, 1, start), ctx(topic, &[], glossary()));

    // Auto key points from the notes worker.
    for id in 2..=5 {
        assert!(closed(&mut engine, id, start.add_ms(id as i64 * 1_000)).is_some());
    }
    clock.set(start.add_ms(180_000));
    let (job_id, note_id, batch_end_seq, last_line_at) = engine
        .handle(PipelineInput::Tick)
        .into_iter()
        .find_map(|a| match a {
            PipelineAction::StartKeynotes {
                job_id,
                note_id,
                batch_end_seq,
                last_line_at,
                ..
            } => Some((job_id, note_id, batch_end_seq, last_line_at)),
            _ => None,
        })
        .expect("keynotes dispatched");
    let _ = engine.handle(PipelineInput::KeynotesResult {
        job_id,
        note_id: note_id.clone(),
        batch_end_seq,
        last_line_at,
        outcome: Ok(KeynoteOutput {
            items: vec!["Auto 1".to_string(), "Auto 2".to_string()],
            usage: Usage::default(),
        }),
    });
    assert_eq!(
        closed(&mut engine, 6, start.add_ms(181_000)),
        ctx(topic, &["Auto 1", "Auto 2"], glossary())
    );

    // Memos and pins: 12 items in total, only the last 10 are sent.
    let item_at = |n: i64| start.add_ms(200_000 + n * 1_000);
    for n in 1..=5 {
        add_memo(&mut engine, item_at(2 * n), &format!("Memo {n}"));
        add_pin(&mut engine, item_at(2 * n + 1), &format!("Pin {n}"));
    }
    let last_ten = [
        "Memo 1", "Pin 1", "Memo 2", "Pin 2", "Memo 3", "Pin 3", "Memo 4", "Pin 4", "Memo 5",
        "Pin 5",
    ];
    let expected = ctx(topic, &last_ten, glossary());
    assert_eq!(closed(&mut engine, 7, start.add_ms(220_000)), expected);
    assert_eq!(partial(&mut engine, 8, start.add_ms(221_000)), expected);
    assert_eq!(reply(&mut engine), expected);
    assert_eq!(compose(&mut engine, 1), expected);

    // Edit (e) and delete (Del) are reflected on the next request.
    let _ = engine.handle(PipelineInput::Ui(UiCommand::EditNoteItem {
        note: note_id.clone(),
        at: item_at(11),
        old_text: "Pin 5".to_string(),
        new_text: "Pin 5 edited".to_string(),
    }));
    let _ = engine.handle(PipelineInput::Ui(UiCommand::RemoveNoteItem {
        note: note_id,
        at: item_at(10),
        text: "Memo 5".to_string(),
    }));
    let after_edit = ctx(
        topic,
        &[
            "Auto 2",
            "Memo 1",
            "Pin 1",
            "Memo 2",
            "Pin 2",
            "Memo 3",
            "Pin 3",
            "Memo 4",
            "Pin 4",
            "Pin 5 edited",
        ],
        glossary(),
    );
    assert_eq!(closed(&mut engine, 9, start.add_ms(230_000)), after_edit);
    assert_eq!(compose(&mut engine, 2), after_edit);
}

#[test]
fn cold_start_seeds_last_six_previous_items_until_the_active_note_gets_one() {
    let dir = TempDir::new("cold_start");
    let prev_start = ts_kst(2026, 11, 29, 14, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0);
    seed_previous_note(dir.path(), prev_start);
    let clock = Arc::new(ManualClock::new(run_start));
    let store = DataStore::with_offset(dir.path(), "ctx-cold", kst());
    let mut engine = make_engine("", Vec::new(), clock, Some(store));

    let previous = ctx(
        None,
        &["Prev 3", "Prev 4", "Prev 5", "Prev 6", "Prev 7", "Prev 8"],
        Vec::new(),
    );
    assert_eq!(closed(&mut engine, 1, run_start), previous);
    // Caption lines alone do not replace the previous note's items.
    assert_eq!(closed(&mut engine, 2, run_start.add_ms(1_000)), previous);
    assert_eq!(reply(&mut engine), previous);

    add_pin(&mut engine, run_start.add_ms(2_000), "Fresh pin");
    let active = ctx(None, &["Fresh pin"], Vec::new());
    assert_eq!(closed(&mut engine, 3, run_start.add_ms(3_000)), active);
    assert_eq!(reply(&mut engine), active);
}

#[test]
fn clear_live_drops_note_items_but_keeps_topic_and_glossary() {
    let dir = TempDir::new("clear_live");
    let prev_start = ts_kst(2026, 11, 29, 14, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0);
    seed_previous_note(dir.path(), prev_start);
    let clock = Arc::new(ManualClock::new(run_start));
    let store = DataStore::with_offset(dir.path(), "ctx-clear", kst());
    let mut engine = make_engine("Release sync", glossary(), clock, Some(store));
    let topic = Some("Release sync");

    assert_eq!(
        closed(&mut engine, 1, run_start),
        ctx(
            topic,
            &["Prev 3", "Prev 4", "Prev 5", "Prev 6", "Prev 7", "Prev 8"],
            glossary()
        )
    );
    let _ = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    }));
    assert_eq!(
        closed(&mut engine, 2, run_start.add_ms(1_000)),
        ctx(topic, &[], glossary())
    );

    add_memo(&mut engine, run_start.add_ms(2_000), "Ship on Friday");
    assert_eq!(
        compose(&mut engine, 1),
        ctx(topic, &["Ship on Friday"], glossary())
    );
    let _ = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(3),
    }));
    let cleared = ctx(topic, &[], glossary());
    assert_eq!(compose(&mut engine, 2), cleared);
    assert_eq!(closed(&mut engine, 3, run_start.add_ms(3_000)), cleared);
    assert_eq!(reply(&mut engine), cleared);
}

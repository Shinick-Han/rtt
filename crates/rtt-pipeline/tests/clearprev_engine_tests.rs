//! W2 clearprev engine test (`docs/clearprev-plan.md` CP-2, CP-3, section 3 test 2):
//! When the engine holds a `resume_candidate` from startup, sending `UiCommand::ClearLive`
//! discards `resume_candidate` so a subsequent `UiCommand::RequestSummary` (F8) does NOT emit
//! `NoteEvent::Resumed` and leaves the saved previous note file untouched on disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    Config, Keynote, KeynoteKind, NoteEvent, NoteId, NoteSink, NotesExport, NotesSettings,
    SentenceId, SharedNotesSettings, Timestamp, UiCommand, UiUpdate,
};
use rtt_notes::{load_note_from_path, note_json_path, save_note, NoteRecord};
use rtt_pipeline::{PipelineAction, PipelineEngine, PipelineInput};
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
            "rtt-pipeline-clearprev-{prefix}-{}-{seq}",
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

fn seed_previous_note(dir: &Path, started_at: Timestamp) -> NoteRecord {
    let mut rec = NoteRecord::new(
        NoteId("20261129-140000".to_string()),
        "RTT 2026-11-29 14:00".to_string(),
        started_at,
        NotesExport::Off,
    );
    rec.push_keynotes(vec![Keynote {
        at: started_at.add_ms(60_000),
        text: "Previous note key point".to_string(),
        kind: KeynoteKind::Auto,
    }]);
    rec.push_summary(
        started_at.add_ms(120_000),
        "## Overview\nPrevious note summary.".to_string(),
    );
    rec.ended = true;
    save_note(dir, &rec, kst()).expect("save previous note");
    rec
}

#[test]
fn cp2_clear_live_discards_resume_candidate_so_request_summary_does_not_resume_previous_note() {
    let dir = TempDir::new("clear_prev");
    let note_start = ts_kst(2026, 11, 29, 14, 0, 0);
    let run_start = ts_kst(2026, 11, 29, 15, 0, 0);
    let prev = seed_previous_note(dir.path(), note_start);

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

    // Startup loaded the previous note candidate and sent UiUpdate::PreviousNote.
    assert!(
        ui.updates()
            .iter()
            .any(|u| matches!(u, UiUpdate::PreviousNote(v) if v.id.as_ref() == Some(&prev.id))),
        "expected startup PreviousNote update"
    );

    // ClearLive must discard resume_candidate (CP-2).
    let clear_actions = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(1),
    }));
    assert!(clear_actions.is_empty());

    // Subsequent RequestSummary (F8) must NOT resume the previous note!
    let summary_actions = engine.handle(PipelineInput::Ui(UiCommand::RequestSummary));
    assert!(
        !summary_actions
            .iter()
            .any(|a| matches!(a, PipelineAction::LoadNoteLines { .. })),
        "expected no LoadNoteLines resume action, got {summary_actions:?}"
    );
    assert!(
        !note_sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Resumed { .. })),
        "expected no NoteEvent::Resumed after ClearLive, got {:?}",
        note_sink.events()
    );

    // CP-3: The previous note file on disk must remain intact.
    let saved_path = note_json_path(dir.path(), &prev.id);
    let reloaded = load_note_from_path(&saved_path).expect("previous note file preserved");
    assert_eq!(reloaded.id, prev.id);
    assert_eq!(reloaded.blocks.len(), prev.blocks.len());
}

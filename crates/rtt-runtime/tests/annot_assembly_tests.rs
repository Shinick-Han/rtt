//! Headless assembly integration test verifying `rtt-runtime` wires `AddMemo`, `PinKeynote`,
//! `EditNoteItem`, `RemoveNoteItem`, and `LoadAnnotations` through `AssembledRuntime`
//! (`docs/annot-plan.md` section 7 W1).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtt_core::{
    Annotation, CaptionSource, Config, FixedAvailability, Keynote, KeynoteKind, NoteId,
    NotesExport, NullNoteTaker, SharedNotesSettings, Timestamp, UiCommand, UiUpdate,
};
use rtt_notes::{note_json_path, save_note, NoteRecord};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::SharedEngineGate;
use rtt_store::{parse_rfc3339_timestamp, UtcOffset};
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplaySource,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-runtime-annot-{prefix}-{}-{seq}",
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

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

#[test]
fn assembled_runtime_handles_memo_pin_edit_remove_and_load_annotations() {
    let data_dir = TempDir::new("data");
    let saved_dir = TempDir::new("saved");

    let old_at = ts_kst(2026, 11, 25, 11, 0, 0);
    let mut old_note = NoteRecord::new(
        NoteId("20261125-110000".to_string()),
        "RTT 2026-11-25 11:00".to_string(),
        old_at,
        NotesExport::Off,
    );
    old_note.push_keynotes(vec![
        Keynote {
            at: old_at.add_ms(10_000),
            text: "Older pinned point".to_string(),
            kind: KeynoteKind::Pinned,
        },
        Keynote {
            at: old_at.add_ms(20_000),
            text: "Older memo note".to_string(),
            kind: KeynoteKind::Memo,
        },
    ]);
    old_note.ended = true;
    save_note(data_dir.path(), &old_note, kst()).expect("save old note");

    let now = ts_kst(2026, 11, 29, 18, 0, 0);
    let ui = Arc::new(RecordingUiSink::new());
    let cfg = Config {
        notes_enabled: false,
        ..Config::default()
    };
    let notes_settings = SharedNotesSettings::new(cfg.notes_settings());

    let (runtime, cmd_sink) = AssembledRuntime::start_gated_with_saved_dir(
        AssemblyConfig {
            data_dir: data_dir.path().to_path_buf(),
            config: cfg,
            startup_notices: Vec::new(),
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(NullNoteTaker),
            notes_settings,
            llm_available: Arc::new(FixedAvailability(true)),
            clock: Arc::new(ManualClock::new(now)),
            utc_offset: kst(),
            session_id: Some("annot-assembly-run".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(|| {
            Box::new(ReplaySource::new(Vec::new(), ReplayMode::Immediate)) as Box<dyn CaptionSource>
        }),
        Arc::clone(&ui) as Arc<dyn rtt_core::UiSink>,
        Arc::new(SharedEngineGate::default()),
        saved_dir.path().to_path_buf(),
    )
    .expect("start_gated_with_saved_dir");

    // 1. LoadAnnotations reads persisted notes off-thread and emits UiUpdate::Annotations.
    cmd_sink(UiCommand::LoadAnnotations {
        from: old_at,
        to: old_at.add_ms(30_000),
    });
    assert!(
        wait_until(Duration::from_secs(3), || {
            ui.updates()
                .iter()
                .any(|u| matches!(u, UiUpdate::Annotations(items) if items.len() == 2))
        }),
        "expected UiUpdate::Annotations with 2 items, got: {:?}",
        ui.updates()
    );
    let loaded = ui
        .updates()
        .into_iter()
        .find_map(|u| match u {
            UiUpdate::Annotations(items) => Some(items),
            _ => None,
        })
        .expect("annotations update");
    assert_eq!(
        loaded,
        vec![
            Annotation {
                at: old_at.add_ms(10_000),
                kind: KeynoteKind::Pinned,
                text: "Older pinned point".to_string(),
                note: old_note.id.clone(),
            },
            Annotation {
                at: old_at.add_ms(20_000),
                kind: KeynoteKind::Memo,
                text: "Older memo note".to_string(),
                note: old_note.id.clone(),
            },
        ]
    );

    // 2. AddMemo + PinKeynote start a new note even with notes_enabled=false and persist via NotesService.
    let memo_at = now.add_ms(1_000);
    let pin_at = now.add_ms(2_000);
    cmd_sink(UiCommand::AddMemo {
        at: memo_at,
        text: "Check release checklist".to_string(),
    });
    cmd_sink(UiCommand::PinKeynote {
        at: pin_at,
        text: "Freeze builds at 6pm".to_string(),
    });

    assert!(
        wait_until(Duration::from_secs(3), || {
            ui.updates().iter().rev().any(|u| {
                matches!(
                    u,
                    UiUpdate::Notes(v)
                        if v.keynotes.len() == 2
                            && v.keynotes[0].kind == KeynoteKind::Memo
                            && v.keynotes[1].kind == KeynoteKind::Pinned
                )
            })
        }),
        "expected NotesView with memo and pin, got: {:?}",
        ui.updates()
    );

    let new_note_id = NoteId("20261129-180000".to_string());
    assert!(
        wait_until(Duration::from_secs(3), || {
            note_json_path(data_dir.path(), &new_note_id).exists()
        }),
        "expected NotesService to persist new note JSON on disk"
    );

    // 3. EditNoteItem and RemoveNoteItem update live NotesView state cleanly.
    cmd_sink(UiCommand::EditNoteItem {
        note: new_note_id.clone(),
        at: memo_at,
        old_text: "Check release checklist".to_string(),
        new_text: "Release checklist verified".to_string(),
    });
    cmd_sink(UiCommand::RemoveNoteItem {
        note: new_note_id.clone(),
        at: pin_at,
        text: "Freeze builds at 6pm".to_string(),
    });

    assert!(
        wait_until(Duration::from_secs(3), || {
            ui.updates().iter().rev().any(|u| {
                matches!(
                    u,
                    UiUpdate::Notes(v)
                        if v.id.as_ref() == Some(&new_note_id)
                            && v.keynotes.len() == 1
                            && v.keynotes[0].text == "Release checklist verified"
                )
            })
        }),
        "expected NotesView to reflect edit + remove, got: {:?}",
        ui.updates()
    );

    cmd_sink(UiCommand::Quit);
    let _ = runtime.shutdown();
}

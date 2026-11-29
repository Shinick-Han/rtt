//! Tests for resuming persisted notes and loading previous note records
//! (`docs/resume-plan.md` sections 3.1, 3.3, and 6).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    ExportState, Keynote, NoteEvent, NoteId, NoteSink, NotesExport, NotesSettings,
    SharedNotesSettings, Timestamp, UiSink, UiUpdate,
};
use rtt_notes::{
    load_note_from_path, load_previous_note, load_previous_note_record, note_json_path,
    note_md_path, note_record_to_view, notes_dir, render_local_markdown, save_note, CliError,
    CliKind, CliOutput, CliRunner, NoteBlock, NoteRecord, NotesService, UtcOffset,
    PREVIOUS_NOTE_MAX_AGE_MS, REVIEWS_FILE_NAME,
};

const TEST_HANG_GUARD: Duration = Duration::from_secs(30);

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-notes-resume-{label}-{}-{seq}",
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

#[derive(Default)]
struct RecordingUiSink {
    updates: Mutex<Vec<UiUpdate>>,
}

impl RecordingUiSink {
    fn export_states(&self) -> Vec<ExportState> {
        self.updates
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                UiUpdate::NotesExport(state) => Some(state.clone()),
                _ => None,
            })
            .collect()
    }
}

impl UiSink for RecordingUiSink {
    fn send(&self, update: UiUpdate) {
        self.updates.lock().unwrap().push(update);
    }
}

#[derive(Debug, Clone)]
struct RecordedCall {
    args: Vec<String>,
}

type FakeResponder = Box<dyn Fn(&Path, &[String]) -> Result<CliOutput, CliError> + Send + Sync>;

struct FakeCliRunner {
    calls: Mutex<Vec<RecordedCall>>,
    responder: FakeResponder,
}

impl FakeCliRunner {
    fn new<F>(f: F) -> Arc<Self>
    where
        F: Fn(&Path, &[String]) -> Result<CliOutput, CliError> + Send + Sync + 'static,
    {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            responder: Box::new(f),
        })
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl CliRunner for FakeCliRunner {
    fn run(
        &self,
        program: &Path,
        args: &[String],
        _timeout: Duration,
    ) -> Result<CliOutput, CliError> {
        self.calls.lock().unwrap().push(RecordedCall {
            args: args.to_vec(),
        });
        (self.responder)(program, args)
    }
}

fn ok_out(stdout: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code: Some(0),
        stdout: stdout.to_string(),
        stderr: String::new(),
    })
}

fn create_fake_npm_cli_dir(base: &Path, kind: CliKind) -> PathBuf {
    let exe = kind.executable_names()[0];
    let bin_path = base
        .join("node_modules")
        .join("@bitefoundry")
        .join(kind.npm_package())
        .join("bin")
        .join(exe);
    fs::create_dir_all(bin_path.parent().unwrap()).unwrap();
    fs::write(&bin_path, b"fake binary").unwrap();
    bin_path
}

fn ts_utc(hour: u8, minute: u8) -> Timestamp {
    // 2026-11-28T00:00:00Z in Unix seconds = 1795824000
    let base_secs: i64 = 1_795_824_000;
    let secs = base_secs + i64::from(hour) * 3600 + i64::from(minute) * 60;
    Timestamp::from_millis(secs * 1_000)
}

#[test]
fn w1_resume_reopens_persisted_note_appends_blocks_preserves_metadata_and_updates_md() {
    let data = TempDir::new("local-append");
    let id = NoteId("20261128-143600".to_string());
    let orig_title = "RTT 2026-11-28 14:36".to_string();
    let orig_started_at = ts_utc(14, 36);

    let mut initial = NoteRecord::new(
        id.clone(),
        orig_title.clone(),
        orig_started_at,
        NotesExport::Off,
    );
    initial.push_keynotes(vec![Keynote {
        at: ts_utc(14, 38),
        text: "Earlier decision on API contract".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    initial.push_summary(ts_utc(14, 42), "## Overview\nInitial summary.".to_string());
    initial.ended = true;
    save_note(data.path(), &initial, UtcOffset::UTC).expect("seed note");

    let ui = Arc::new(RecordingUiSink::default());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });
    let runner = FakeCliRunner::new(|_, _| panic!("local note must not invoke external CLI"));
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::new()),
    );

    // 1. Resumed reopens persisted record with ended=false, keeps all existing fields, emits Local.
    svc.send(NoteEvent::Resumed { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));

    let after_resume = load_note_from_path(&note_json_path(data.path(), &id)).expect("load json");
    assert!(!after_resume.ended);
    assert_eq!(after_resume.title, orig_title);
    assert_eq!(after_resume.started_at, orig_started_at);
    assert_eq!(after_resume.blocks, initial.blocks);
    assert_eq!(after_resume.export, initial.export);
    assert_eq!(ui.export_states(), vec![ExportState::Local]);

    // 2. Subsequent Keynotes and Summary append to the same file and regenerate .md.
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(15, 5),
            text: "Follow-up point after resume".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(15, 10),
        markdown: "## Update\nResumed summary body.".to_string(),
    });
    assert!(svc.wait_idle(TEST_HANG_GUARD));

    let after_append = load_note_from_path(&note_json_path(data.path(), &id)).expect("load json");
    assert!(!after_append.ended);
    assert_eq!(after_append.title, orig_title);
    assert_eq!(after_append.started_at, orig_started_at);
    assert_eq!(after_append.blocks.len(), 4);
    assert_eq!(after_append.blocks[0], initial.blocks[0]);
    assert_eq!(after_append.blocks[1], initial.blocks[1]);
    assert!(matches!(
        &after_append.blocks[2],
        NoteBlock::Keynotes { items } if items.len() == 1 && items[0].text == "Follow-up point after resume"
    ));
    assert!(matches!(
        &after_append.blocks[3],
        NoteBlock::Summary { markdown, .. } if markdown == "## Update\nResumed summary body."
    ));

    let md = fs::read_to_string(note_md_path(data.path(), &id)).expect("read md");
    assert_eq!(md, render_local_markdown(&after_append, UtcOffset::UTC));
    assert!(md.contains("Earlier decision on API contract"));
    assert!(md.contains("Initial summary."));
    assert!(md.contains("Follow-up point after resume"));
    assert!(md.contains("Resumed summary body."));

    // 3. Ended marks ended=true while preserving all appended blocks.
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    let after_end = load_note_from_path(&note_json_path(data.path(), &id)).expect("load json");
    assert!(after_end.ended);
    assert_eq!(after_end.blocks, after_append.blocks);
}

#[test]
fn w1_resume_unknown_note_id_is_ignored_without_creating_files() {
    let data = TempDir::new("unknown-id");
    let missing_id = NoteId("20261128-999999".to_string());

    let ui = Arc::new(RecordingUiSink::default());
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });
    let runner = FakeCliRunner::new(|_, _| panic!("unknown note must not invoke external CLI"));
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::new()),
    );

    svc.send(NoteEvent::Resumed {
        id: missing_id.clone(),
    });
    svc.send(NoteEvent::Keynotes {
        id: missing_id.clone(),
        items: vec![Keynote {
            at: ts_utc(15, 0),
            text: "Should be ignored".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Summary {
        id: missing_id.clone(),
        at: ts_utc(15, 2),
        markdown: "## Ignored".to_string(),
    });
    svc.send(NoteEvent::Ended {
        id: missing_id.clone(),
    });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    assert!(!note_json_path(data.path(), &missing_id).exists());
    assert!(!note_md_path(data.path(), &missing_id).exists());
    assert!(ui.export_states().is_empty());
}

#[test]
fn w1_resume_continues_remote_export_from_saved_cursor_with_fake_cli() {
    let data = TempDir::new("remote-cursor");
    let fake_path_dir = TempDir::new("remote-path");
    let _obs_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Obsidian);

    let id = NoteId("20261128-143600".to_string());
    let target = NotesExport::Obsidian {
        vault: "vault-1".to_string(),
        vault_name: "Personal".to_string(),
        folder: "RTT".to_string(),
    };
    let remote_rel_path = "RTT/RTT 2026-11-28 1436.md".to_string();

    let mut initial = NoteRecord::new(
        id.clone(),
        "RTT 2026-11-28 14:36".to_string(),
        ts_utc(14, 36),
        target.clone(),
    );
    initial.push_keynotes(vec![Keynote {
        at: ts_utc(14, 38),
        text: "Already exported keynote".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    initial.push_summary(
        ts_utc(14, 42),
        "## Overview\nAlready exported summary.".to_string(),
    );
    initial.ended = true;
    initial.export.remote_handle = Some(remote_rel_path.clone());
    initial.export.exported_blocks = 2;
    initial.export.exported_items_in_block = 0;
    initial.export.exported_summary_chars = 0;
    save_note(data.path(), &initial, UtcOffset::UTC).expect("seed exported note");

    let appended_chunks: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let appended_chunks_clone = Arc::clone(&appended_chunks);
    let runner = FakeCliRunner::new(move |_prog, args| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.get(0..2) == Some(&["notes".to_string(), "create".to_string()]) {
            panic!("resumed note with remote_handle must append, never recreate");
        }
        if args.get(0..2) == Some(&["notes".to_string(), "append".to_string()]) {
            let text = args.last().expect("append text arg").clone();
            appended_chunks_clone.lock().unwrap().push(text);
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected CLI args: {args:?}");
    });

    let ui = Arc::new(RecordingUiSink::default());
    // Current global setting is Off; resumed note must retain its own Obsidian export target.
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Off,
        review: false,
    });
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(OsString::from(fake_path_dir.path().as_os_str())),
    );

    svc.send(NoteEvent::Resumed { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(
        ui.export_states().is_empty(),
        "non-Off resumed note must match Started and not emit ExportState::Local"
    );
    assert!(
        appended_chunks.lock().unwrap().is_empty(),
        "Resumed alone must not append anything"
    );

    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(15, 1),
            text: "New keynote after resume".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(15, 5),
        markdown: "## Follow-up\nNew summary after resume.".to_string(),
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    let chunks = appended_chunks.lock().unwrap().clone();
    assert_eq!(
        chunks.len(),
        2,
        "expected one append for keynotes and one for summary: {chunks:?}"
    );
    let joined = chunks.join("\n");
    assert!(joined.contains("New keynote after resume"), "{joined}");
    assert!(joined.contains("New summary after resume."), "{joined}");
    assert!(
        !joined.contains("Already exported keynote"),
        "already exported keynote must not be re-exported:\n{joined}"
    );
    assert!(
        !joined.contains("Already exported summary."),
        "already exported summary must not be re-exported:\n{joined}"
    );

    let append_calls: Vec<_> = runner
        .calls()
        .into_iter()
        .filter(|c| c.args.get(0..2) == Some(&["notes".to_string(), "append".to_string()]))
        .collect();
    assert_eq!(append_calls.len(), 2);
    for call in &append_calls {
        assert!(
            call.args.contains(&remote_rel_path),
            "append must target existing remote_handle: {:?}",
            call.args
        );
    }

    let final_rec =
        load_note_from_path(&note_json_path(data.path(), &id)).expect("load final json");
    assert!(final_rec.ended);
    assert_eq!(final_rec.export.target, target);
    assert_eq!(
        final_rec.export.remote_handle.as_deref(),
        Some(remote_rel_path.as_str())
    );
    assert_eq!(final_rec.export.exported_blocks, 4);
    assert_eq!(
        ui.export_states().last(),
        Some(&ExportState::Saved {
            target: "Obsidian · Personal".to_string(),
        })
    );
}

#[test]
fn w1_load_previous_note_record_matches_load_previous_note_selection() {
    let dir = TempDir::new("prev-record");
    let now = Timestamp::from_millis(1_795_930_000_000);

    // Too old (> 7 days): must be skipped.
    let mut expired = NoteRecord::new(
        NoteId("20261120-100000".to_string()),
        "RTT 2026-11-20 10:00".to_string(),
        now.add_ms(-(PREVIOUS_NOTE_MAX_AGE_MS + 60_000)),
        NotesExport::Off,
    );
    expired.push_keynotes(vec![Keynote {
        at: now.add_ms(-(PREVIOUS_NOTE_MAX_AGE_MS + 1)),
        text: "Expired point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    save_note(dir.path(), &expired, UtcOffset::UTC).unwrap();

    // Empty note (no content): must be skipped.
    let empty = NoteRecord::new(
        NoteId("20261129-145900".to_string()),
        "RTT 2026-11-29 14:59".to_string(),
        now.add_ms(-30_000),
        NotesExport::Off,
    );
    save_note(dir.path(), &empty, UtcOffset::UTC).unwrap();

    // Older valid note.
    let mut older = NoteRecord::new(
        NoteId("20261129-120000".to_string()),
        "RTT 2026-11-29 12:00".to_string(),
        now.add_ms(-2 * 3_600_000),
        NotesExport::Off,
    );
    older.push_keynotes(vec![Keynote {
        at: now.add_ms(-2 * 3_600_000 + 60_000),
        text: "Older valid point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    older.ended = true;
    save_note(dir.path(), &older, UtcOffset::UTC).unwrap();

    // Newer valid note with Obsidian cursor.
    let mut newer = NoteRecord::new(
        NoteId("20261129-143600".to_string()),
        "RTT 2026-11-29 14:36".to_string(),
        now.add_ms(-1_800_000),
        NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
    );
    newer.push_keynotes(vec![Keynote {
        at: now.add_ms(-1_200_000),
        text: "Newer valid point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    newer.push_summary(now.add_ms(-600_000), "## Summary\nReady.".to_string());
    newer.export.remote_handle = Some("RTT/RTT 2026-11-29 1436.md".to_string());
    newer.export.exported_blocks = 2;
    newer.ended = true;
    save_note(dir.path(), &newer, UtcOffset::UTC).unwrap();

    fs::write(notes_dir(dir.path()).join(REVIEWS_FILE_NAME), "{}").unwrap();
    fs::write(notes_dir(dir.path()).join("corrupt.json"), "{not-json").unwrap();

    let rec = load_previous_note_record(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None)
        .expect("record selected");
    let view =
        load_previous_note(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None).expect("view selected");
    assert_eq!(rec, newer);
    assert_eq!(note_record_to_view(&rec), view);

    let fallback_rec =
        load_previous_note_record(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, Some(&newer.id))
            .expect("fallback record");
    let fallback_view =
        load_previous_note(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, Some(&newer.id))
            .expect("fallback view");
    assert_eq!(fallback_rec, older);
    assert_eq!(note_record_to_view(&fallback_rec), fallback_view);

    assert!(load_previous_note_record(dir.path(), now, -1, None).is_none());
    assert!(load_previous_note(dir.path(), now, -1, None).is_none());
}

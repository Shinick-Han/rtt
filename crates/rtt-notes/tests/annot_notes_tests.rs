//! Tests for `annot-plan` W3 M1: A-4 Markdown formats, legacy JSON compatibility,
//! D-4 local remove/edit and export cursor adjustment, and D-5 remote Obsidian/Notion sync.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rtt_core::{
    Keynote, KeynoteKind, NoteEvent, NoteId, NoteSink, NotesExport, NotesSettings,
    SharedNotesSettings, Timestamp, UiSink, UiUpdate,
};
use rtt_notes::{
    format_keynote_content, format_keynote_line, load_note_from_path, next_export_chunk,
    note_json_path, note_md_path, render_local_markdown, save_note, CliError, CliKind, CliOutput,
    CliRunner, NoteBlock, NoteRecord, NotesService, UtcOffset,
};

const TEST_HANG_GUARD: Duration = Duration::from_secs(30);

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-annot-notes-{label}-{}-{seq}",
            std::process::id()
        ));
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
    notify: Condvar,
}

impl RecordingUiSink {
    fn notices(&self) -> Vec<String> {
        self.updates
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                UiUpdate::Notice(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    fn clear(&self) {
        self.updates.lock().unwrap().clear();
    }
}

impl UiSink for RecordingUiSink {
    fn send(&self, update: UiUpdate) {
        self.updates.lock().unwrap().push(update);
        self.notify.notify_all();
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

fn err_out(code: i32, stdout: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code: Some(code),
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

fn ts_kst(hour: u8, minute: u8) -> Timestamp {
    // 2026-11-29T00:00:00+09:00 = 2026-11-28T15:00:00Z = 1795878000 Unix seconds
    let base_secs: i64 = 1_795_878_000;
    let secs = base_secs + i64::from(hour) * 3600 + i64::from(minute) * 60;
    Timestamp::from_millis(secs * 1_000)
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

fn obsidian_export() -> NotesExport {
    NotesExport::Obsidian {
        vault: "vault-1".to_string(),
        vault_name: "Work".to_string(),
        folder: "RTT".to_string(),
    }
}

fn notion_export() -> NotesExport {
    NotesExport::Notion {
        parent: "parent-1".to_string(),
        parent_title: "Meetings".to_string(),
        review_db: None,
        review_db_title: None,
    }
}

fn shared_settings(export: NotesExport) -> SharedNotesSettings {
    SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export,
    })
}

// ============================================================================
// A-4: Markdown formatting and A-3 legacy JSON loading
// ============================================================================

#[test]
fn a4_markdown_formats_auto_pinned_and_memo_lines_and_export_chunks() {
    let auto = Keynote {
        at: ts_kst(14, 36),
        text: "Auto point".to_string(),
        kind: KeynoteKind::Auto,
    };
    let pinned = Keynote {
        at: ts_kst(14, 37),
        text: "Pinned decision".to_string(),
        kind: KeynoteKind::Pinned,
    };
    let memo = Keynote {
        at: ts_kst(14, 38),
        text: "Follow up\nwith Alice".to_string(),
        kind: KeynoteKind::Memo,
    };

    assert_eq!(format_keynote_content(&auto, kst()), "14:36 Auto point");
    assert_eq!(format_keynote_line(&auto, kst()), "- 14:36 Auto point");

    assert_eq!(
        format_keynote_content(&pinned, kst()),
        "14:37 \u{2605} Pinned decision"
    );
    assert_eq!(
        format_keynote_line(&pinned, kst()),
        "- 14:37 \u{2605} Pinned decision"
    );

    assert_eq!(
        format_keynote_content(&memo, kst()),
        "14:38 Memo: Follow up with Alice"
    );
    assert_eq!(
        format_keynote_line(&memo, kst()),
        "- 14:38 Memo: Follow up with Alice"
    );

    let mut rec = NoteRecord::new(
        NoteId("20261129-143000".to_string()),
        "RTT 2026-11-29 14:30".to_string(),
        ts_kst(14, 30),
        obsidian_export(),
    );
    rec.push_keynotes(vec![auto, pinned, memo]);

    let md = render_local_markdown(&rec, kst());
    assert_eq!(
        md,
        "# RTT 2026-11-29 14:30\n\n## Key points\n- 14:36 Auto point\n- 14:37 \u{2605} Pinned decision\n- 14:38 Memo: Follow up with Alice\n"
    );

    let (chunk, next_b, next_i, next_s) = next_export_chunk(&rec, kst(), None).unwrap();
    assert_eq!(
        chunk,
        "## Key points\n- 14:36 Auto point\n- 14:37 \u{2605} Pinned decision\n- 14:38 Memo: Follow up with Alice"
    );
    assert_eq!((next_b, next_i, next_s), (0, 3, 0));
}

#[test]
fn a3_legacy_note_json_without_kind_loads_as_auto_and_renders_unchanged() {
    let dir = TempDir::new("legacy-json");
    let id = NoteId("20261129-120000".to_string());
    let json_path = note_json_path(dir.path(), &id);
    fs::create_dir_all(json_path.parent().unwrap()).unwrap();

    let ts_ms = ts_kst(12, 5).as_millis();
    let legacy_json = format!(
        r#"{{
  "id": "20261129-120000",
  "title": "RTT 2026-11-29 12:00",
  "started_at": {ts_ms},
  "blocks": [
    {{
      "kind": "keynotes",
      "items": [
        {{ "at": {ts_ms}, "text": "Legacy auto item" }}
      ]
    }}
  ],
  "ended": true,
  "export": {{
    "target": {{ "target": "off" }},
    "exported_blocks": 0,
    "exported_items_in_block": 0,
    "failure_notified": false
  }}
}}"#
    );
    fs::write(&json_path, legacy_json).unwrap();

    let loaded = load_note_from_path(&json_path).expect("legacy json must load");
    assert_eq!(loaded.blocks.len(), 1);
    let NoteBlock::Keynotes { items } = &loaded.blocks[0] else {
        panic!("expected keynotes block");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, KeynoteKind::Auto);
    assert_eq!(items[0].text, "Legacy auto item");

    let md = render_local_markdown(&loaded, kst());
    assert!(md.contains("- 12:05 Legacy auto item\n"));
}

// ============================================================================
// D-4: Cursor adjustment & record mutation invariants
// ============================================================================

#[test]
fn d4_remove_and_edit_adjust_cursor_across_block_boundaries() {
    let mut rec = NoteRecord::new(
        NoteId("20261129-150000".to_string()),
        "RTT 2026-11-29 15:00".to_string(),
        ts_kst(15, 0),
        obsidian_export(),
    );
    let t1 = ts_kst(15, 1);
    let t2 = ts_kst(15, 2);
    let t3 = ts_kst(15, 3);
    rec.push_keynotes(vec![
        Keynote {
            at: t1,
            text: "Dup".to_string(),
            kind: KeynoteKind::Auto,
        },
        Keynote {
            at: t1,
            text: "Dup".to_string(),
            kind: KeynoteKind::Pinned,
        },
        Keynote {
            at: t2,
            text: "Pending memo".to_string(),
            kind: KeynoteKind::Memo,
        },
    ]);
    rec.export.remote_handle = Some("RTT/note.md".to_string());
    rec.export.exported_blocks = 0;
    rec.export.exported_items_in_block = 2; // First two exported, third pending.

    // Remove first of two duplicate (at, text) entries: decrements exported_items_in_block 2 -> 1.
    let removed_first = rec.remove_item(t1, "Dup", kst()).expect("removed first");
    assert!(removed_first.was_exported);
    assert_eq!(removed_first.item.kind, KeynoteKind::Auto);
    assert_eq!(removed_first.line, "- 15:01 Dup");
    assert_eq!(rec.export.exported_blocks, 0);
    assert_eq!(rec.export.exported_items_in_block, 1);

    // Edit unexported third item (now at index 1): preserves kind, was_exported = false.
    let edited_pending = rec
        .edit_item(t2, "Pending memo", "Updated pending", kst())
        .expect("edited pending");
    assert!(!edited_pending.was_exported);
    assert_eq!(edited_pending.item.kind, KeynoteKind::Memo);
    assert_eq!(edited_pending.old_line, "- 15:02 Memo: Pending memo");
    assert_eq!(edited_pending.new_line, "- 15:02 Memo: Updated pending");
    assert_eq!(rec.export.exported_items_in_block, 1);

    // Remove unexported item (index 1): cursor stays at 1, was_exported = false.
    let removed_pending = rec
        .remove_item(t2, "Updated pending", kst())
        .expect("removed pending");
    assert!(!removed_pending.was_exported);
    assert_eq!(rec.export.exported_blocks, 0);
    assert_eq!(rec.export.exported_items_in_block, 1);

    // Append summary after keynotes, then delete the last remaining keynote in block 0.
    rec.push_summary(t3, "Summary body".to_string());
    rec.normalize_export_cursor();
    assert_eq!(rec.export.exported_blocks, 1);
    assert_eq!(rec.export.exported_items_in_block, 0);

    let removed_last = rec
        .remove_item(t1, "Dup", kst())
        .expect("removed second dup");
    assert!(removed_last.was_exported);
    assert_eq!(removed_last.item.kind, KeynoteKind::Pinned);
    assert_eq!(removed_last.line, "- 15:01 \u{2605} Dup");

    // Empty Keynotes block was dropped and exported_blocks shifted from 1 -> 0 (pointing to Summary).
    assert_eq!(rec.blocks.len(), 1);
    assert!(matches!(rec.blocks[0], NoteBlock::Summary { .. }));
    assert_eq!(rec.export.exported_blocks, 0);
    assert_eq!(rec.export.exported_items_in_block, 0);
    assert!(rec.has_pending_export());
    let (chunk, next_b, next_i, _) = next_export_chunk(&rec, kst(), None).unwrap();
    assert!(chunk.contains("## Summary"));
    assert!(chunk.contains("Summary body"));
    assert_eq!((next_b, next_i), (1, 0));
}

#[test]
fn d4_local_remove_and_edit_persist_previous_note_loaded_from_disk_without_cli() {
    let data = TempDir::new("prev-local");
    let prev_id = NoteId("20261129-110000".to_string());
    let t1 = ts_kst(11, 5);
    let t2 = ts_kst(11, 6);
    let t3 = ts_kst(11, 10);

    let mut prev = NoteRecord::new(
        prev_id.clone(),
        "RTT 2026-11-29 11:00".to_string(),
        ts_kst(11, 0),
        NotesExport::Off,
    );
    prev.push_keynotes(vec![
        Keynote {
            at: t1,
            text: "Keep me".to_string(),
            kind: KeynoteKind::Pinned,
        },
        Keynote {
            at: t2,
            text: "Delete me".to_string(),
            kind: KeynoteKind::Auto,
        },
    ]);
    prev.push_summary(t3, "Previous summary".to_string());
    prev.ended = true;
    save_note(data.path(), &prev, kst()).unwrap();

    // Fresh service that does NOT have `prev_id` in memory yet.
    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_, _| panic!("no CLI call expected for local-only note"));
    let settings = shared_settings(NotesExport::Off);
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(OsString::new()),
    );

    service.send(NoteEvent::ItemRemoved {
        id: prev_id.clone(),
        at: t2,
        text: "Delete me".to_string(),
    });
    service.send(NoteEvent::ItemEdited {
        id: prev_id.clone(),
        at: t1,
        old_text: "Keep me".to_string(),
        new_text: "Edited pinned".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let reloaded = load_note_from_path(&note_json_path(data.path(), &prev_id)).unwrap();
    assert_eq!(reloaded.blocks.len(), 2);
    let NoteBlock::Keynotes { items } = &reloaded.blocks[0] else {
        panic!("expected keynotes block");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].text, "Edited pinned");
    assert_eq!(items[0].kind, KeynoteKind::Pinned);
    assert!(matches!(
        &reloaded.blocks[1],
        NoteBlock::Summary { markdown, .. } if markdown == "Previous summary"
    ));

    let md = fs::read_to_string(note_md_path(data.path(), &prev_id)).unwrap();
    assert!(md.contains("- 11:05 \u{2605} Edited pinned\n"));
    assert!(!md.contains("Delete me"));
    assert!(md.contains("Previous summary"));
    assert!(ui.notices().is_empty());
    assert!(runner.calls().is_empty());
}

// ============================================================================
// D-5: Obsidian remote delete/edit & failure handling
// ============================================================================

#[test]
fn d5_obsidian_remove_and_edit_call_notes_replace_and_keep_append_cursor_valid() {
    let data = TempDir::new("obs-ok-data");
    let path_dir = TempDir::new("obs-ok-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Obsidian);

    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_prog, args| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.5.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("notes"), Some("create")) => {
                ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1430.md"}"#)
            }
            (Some("notes"), Some("replace")) => ok_out(r#"{"ok":true,"replaced":1}"#),
            (Some("notes"), Some("append")) => ok_out(r#"{"ok":true}"#),
            _ => panic!("unexpected obsidian args: {args:?}"),
        }
    });

    let settings = shared_settings(obsidian_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 36);
    let t2 = ts_kst(14, 38);
    let t3 = ts_kst(14, 40);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: t1,
                text: "Auto point".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: t2,
                text: "Old memo".to_string(),
                kind: KeynoteKind::Memo,
            },
        ],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t1,
        text: "Auto point".to_string(),
    });
    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t2,
        old_text: "Old memo".to_string(),
        new_text: "New memo".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    // Appending another keynote after deleting one must export ONLY the new item (cursor == 1).
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: t3,
            text: "Follow-up pin".to_string(),
            kind: KeynoteKind::Pinned,
        }],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let calls: Vec<Vec<String>> = runner
        .calls()
        .into_iter()
        .map(|c| c.args)
        .filter(|a| a != &["--version"])
        .collect();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0][0..2], ["notes", "create"]);
    assert_eq!(
        calls[1],
        vec![
            "notes",
            "replace",
            "--vault",
            "vault-1",
            "--json",
            "--find",
            "- 14:36 Auto point",
            "--replace",
            "",
            "--",
            "RTT/RTT 2026-11-29 1430.md",
        ]
    );
    assert_eq!(
        calls[2],
        vec![
            "notes",
            "replace",
            "--vault",
            "vault-1",
            "--json",
            "--find",
            "- 14:38 Memo: Old memo",
            "--replace",
            "- 14:38 Memo: New memo",
            "--",
            "RTT/RTT 2026-11-29 1430.md",
        ]
    );
    assert_eq!(calls[3][0..2], ["notes", "append"]);
    assert_eq!(
        calls[3].last().map(String::as_str),
        Some("- 14:40 \u{2605} Follow-up pin")
    );

    assert!(ui.notices().is_empty());
    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(!md.contains("Auto point"));
    assert!(md.contains("- 14:38 Memo: New memo\n"));
    assert!(md.contains("- 14:40 \u{2605} Follow-up pin\n"));
}

#[test]
fn d5_obsidian_failures_keep_local_change_and_emit_exact_notices() {
    let data = TempDir::new("obs-fail-data");
    let path_dir = TempDir::new("obs-fail-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Obsidian);

    let replace_idx = Arc::new(AtomicU64::new(0));
    let replace_idx_c = Arc::clone(&replace_idx);
    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(move |_prog, args| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.5.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("notes"), Some("create")) => {
                ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1430.md"}"#)
            }
            (Some("notes"), Some("replace")) => match replace_idx_c.fetch_add(1, Ordering::Relaxed)
            {
                0 => err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"string not found"}}"#,
                ),
                1 => err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"AMBIGUOUS","message":"multiple matches found"}}"#,
                ),
                _ => Err(CliError::Timeout {
                    timeout: Duration::from_secs(30),
                }),
            },
            _ => panic!("unexpected obsidian args: {args:?}"),
        }
    });

    let settings = shared_settings(obsidian_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 36);
    let t2 = ts_kst(14, 37);
    let t3 = ts_kst(14, 38);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: t1,
                text: "First".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: t2,
                text: "Second".to_string(),
                kind: KeynoteKind::Memo,
            },
            Keynote {
                at: t3,
                text: "Third".to_string(),
                kind: KeynoteKind::Pinned,
            },
        ],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t1,
        text: "First".to_string(),
    });
    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t2,
        old_text: "Second".to_string(),
        new_text: "Second edited".to_string(),
    });
    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t3,
        text: "Third".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let notices = ui.notices();
    assert_eq!(notices.len(), 3);
    assert_eq!(
        notices[0],
        "Removed locally. Obsidian copy unchanged: string not found"
    );
    assert_eq!(
        notices[1],
        "Edited locally. Obsidian copy unchanged: multiple matches found"
    );
    assert!(
        notices[2].starts_with("Removed locally. Obsidian copy unchanged: "),
        "unexpected timeout notice: {}",
        notices[2]
    );

    // Local note still reflects all three local mutations.
    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(!md.contains("First"));
    assert!(md.contains("- 14:37 Memo: Second edited\n"));
    assert!(!md.contains("Third"));
}

#[test]
fn d5_obsidian_unexported_item_skips_remote_replace() {
    let data = TempDir::new("obs-unexp-data");
    let path_dir = TempDir::new("obs-unexp-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Obsidian);

    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_prog, args| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.5.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("notes"), Some("create")) => {
                ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1430.md"}"#)
            }
            (Some("notes"), Some("append")) => err_out(
                1,
                r#"{"ok":false,"error":{"code":"OFFLINE","message":"vault locked"}}"#,
            ),
            (Some("notes"), Some("replace")) => {
                panic!("notes replace must not be called for unexported items")
            }
            _ => panic!("unexpected args: {args:?}"),
        }
    });

    let settings = shared_settings(obsidian_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 36);
    let t2 = ts_kst(14, 37);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: t1,
            text: "Exported item".to_string(),
            kind: KeynoteKind::Auto,
        }],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    // Second item fails to append, so it remains unexported.
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: t2,
            text: "Pending memo".to_string(),
            kind: KeynoteKind::Memo,
        }],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    ui.clear();

    // Edit then remove the unexported item: must mutate locally only, no `notes replace`.
    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t2,
        old_text: "Pending memo".to_string(),
        new_text: "Edited pending".to_string(),
    });
    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t2,
        text: "Edited pending".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    assert!(ui.notices().is_empty());
    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(md.contains("- 14:36 Exported item\n"));
    assert!(!md.contains("Pending memo"));
    assert!(!md.contains("Edited pending"));
}

// ============================================================================
// D-5: Notion remote blocks list -> delete/edit & failure handling
// ============================================================================

#[test]
fn d5_notion_remove_and_edit_paginate_blocks_list_and_call_delete_or_edit() {
    let data = TempDir::new("notion-ok-data");
    let path_dir = TempDir::new("notion-ok-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Notion);

    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_prog, args| {
        if args == ["--version"] {
            return ok_out("notion 0.4.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("pages"), Some("create")) => ok_out(r#"{"ok":true,"id":"page-123"}"#),
            (Some("blocks"), Some("list")) => {
                let has_cursor = args.iter().any(|a| a == "cur-2");
                if !has_cursor {
                    // Page 1: heading_2 with matching text must be ignored; bulleted_list_item has different text.
                    ok_out(
                        r#"{
                            "blocks": [
                                {"id": "blk-heading", "type": "heading_2", "text": "14:37 \u2605 Pinned item"},
                                {"id": "blk-other", "type": "bulleted_list_item", "text": "14:35 Other"}
                            ],
                            "has_more": true,
                            "next_cursor": "cur-2"
                        }"#,
                    )
                } else {
                    // Page 2: one Notion API nested rich_text block and one simplified text block.
                    ok_out(
                        r#"{
                            "results": [
                                {
                                    "id": "blk-pin",
                                    "type": "bulleted_list_item",
                                    "bulleted_list_item": {
                                        "rich_text": [
                                            {"plain_text": "14:37 \u2605 "},
                                            {"plain_text": "Pinned item"}
                                        ]
                                    }
                                },
                                {
                                    "id": "blk-memo",
                                    "type": "bulleted_list_item",
                                    "text": "14:38 Memo: Old memo"
                                }
                            ],
                            "has_more": false,
                            "next_cursor": null
                        }"#,
                    )
                }
            }
            (Some("blocks"), Some("delete")) => ok_out(r#"{"ok":true}"#),
            (Some("blocks"), Some("edit")) => ok_out(r#"{"ok":true}"#),
            _ => panic!("unexpected notion args: {args:?}"),
        }
    });

    let settings = shared_settings(notion_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 37);
    let t2 = ts_kst(14, 38);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: t1,
                text: "Pinned item".to_string(),
                kind: KeynoteKind::Pinned,
            },
            Keynote {
                at: t2,
                text: "Old memo".to_string(),
                kind: KeynoteKind::Memo,
            },
        ],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t1,
        text: "Pinned item".to_string(),
    });
    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t2,
        old_text: "Old memo".to_string(),
        new_text: "New memo".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let calls: Vec<Vec<String>> = runner
        .calls()
        .into_iter()
        .map(|c| c.args)
        .filter(|a| a != &["--version"])
        .collect();
    // pages create + (2x blocks list + blocks delete) + (2x blocks list + blocks edit) = 7 calls
    assert_eq!(calls.len(), 7);
    assert_eq!(calls[0][0..2], ["pages", "create"]);
    assert_eq!(
        calls[1],
        vec!["blocks", "list", "--json", "--limit", "100", "--", "page-123"]
    );
    assert_eq!(
        calls[2],
        vec!["blocks", "list", "--json", "--limit", "100", "--cursor", "cur-2", "--", "page-123"]
    );
    assert_eq!(
        calls[3],
        vec!["blocks", "delete", "--json", "--", "blk-pin"]
    );
    assert_eq!(
        calls[6],
        vec![
            "blocks",
            "edit",
            "--json",
            "--text",
            "14:38 Memo: New memo",
            "--",
            "blk-memo"
        ]
    );

    assert!(ui.notices().is_empty());
    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(!md.contains("Pinned item"));
    assert!(md.contains("- 14:38 Memo: New memo\n"));
}

#[test]
fn d5_notion_not_found_duplicate_and_cli_failure_emit_exact_notices() {
    let data = TempDir::new("notion-fail-data");
    let path_dir = TempDir::new("notion-fail-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Notion);

    let list_idx = Arc::new(AtomicU64::new(0));
    let list_idx_c = Arc::clone(&list_idx);
    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(move |_prog, args| {
        if args == ["--version"] {
            return ok_out("notion 0.4.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("pages"), Some("create")) => ok_out(r#"{"ok":true,"id":"page-999"}"#),
            (Some("blocks"), Some("list")) => match list_idx_c.fetch_add(1, Ordering::Relaxed) {
                0 => {
                    // 0 matching blocks
                    ok_out(
                        r#"{"blocks":[{"id":"blk-x","type":"bulleted_list_item","text":"unrelated"}],"has_more":false}"#,
                    )
                }
                1 => {
                    // 2 matching blocks (duplicate)
                    ok_out(
                        r#"{"blocks":[
                            {"id":"blk-1","type":"bulleted_list_item","text":"14:37 Memo: Dup memo"},
                            {"id":"blk-2","type":"bulleted_list_item","text":"14:37 Memo: Dup memo"}
                        ],"has_more":false}"#,
                    )
                }
                _ => {
                    // 1 matching block, then `blocks delete` will fail
                    ok_out(
                        r#"{"blocks":[
                            {"id":"blk-3","type":"bulleted_list_item","text":"14:38 \u2605 Third pin"}
                        ],"has_more":false}"#,
                    )
                }
            },
            (Some("blocks"), Some("delete")) => err_out(
                1,
                r#"{"ok":false,"error":{"code":"RATE_LIMITED","message":"rate limited"}}"#,
            ),
            (Some("blocks"), Some("edit")) => {
                panic!("blocks edit must not be called when multiple matching items exist")
            }
            _ => panic!("unexpected notion args: {args:?}"),
        }
    });

    let settings = shared_settings(notion_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 36);
    let t2 = ts_kst(14, 37);
    let t3 = ts_kst(14, 38);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: t1,
                text: "Missing remote".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: t2,
                text: "Dup memo".to_string(),
                kind: KeynoteKind::Memo,
            },
            Keynote {
                at: t3,
                text: "Third pin".to_string(),
                kind: KeynoteKind::Pinned,
            },
        ],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));

    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t1,
        text: "Missing remote".to_string(),
    });
    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t2,
        old_text: "Dup memo".to_string(),
        new_text: "Edited locally only".to_string(),
    });
    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t3,
        text: "Third pin".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let notices = ui.notices();
    assert_eq!(
        notices,
        vec![
            "Removed locally. Notion copy unchanged: matching item not found",
            "Edited locally. Notion copy unchanged: multiple matching items found",
            "Removed locally. Notion copy unchanged: rate limited",
        ]
    );

    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(!md.contains("Missing remote"));
    assert!(md.contains("- 14:37 Memo: Edited locally only\n"));
    assert!(!md.contains("Third pin"));
}

#[test]
fn d5_notion_unexported_item_skips_remote_blocks_calls() {
    let data = TempDir::new("notion-unexp-data");
    let path_dir = TempDir::new("notion-unexp-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Notion);

    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_prog, args| {
        if args == ["--version"] {
            return ok_out("notion 0.4.0\n");
        }
        match (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
        ) {
            (Some("pages"), Some("create")) => err_out(
                1,
                r#"{"ok":false,"error":{"code":"OFFLINE","message":"offline"}}"#,
            ),
            (Some("blocks"), _) => {
                panic!("blocks CLI must not be called for unexported items: {args:?}")
            }
            _ => panic!("unexpected args: {args:?}"),
        }
    });

    let settings = shared_settings(notion_export());
    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    let id = NoteId("20261129-143000".to_string());
    let t1 = ts_kst(14, 36);

    service.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-29 14:30".to_string(),
        started_at: ts_kst(14, 30),
    });
    service.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: t1,
            text: "Offline memo".to_string(),
            kind: KeynoteKind::Memo,
        }],
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    ui.clear();

    service.send(NoteEvent::ItemEdited {
        id: id.clone(),
        at: t1,
        old_text: "Offline memo".to_string(),
        new_text: "Offline memo edited".to_string(),
    });
    service.send(NoteEvent::ItemRemoved {
        id: id.clone(),
        at: t1,
        text: "Offline memo edited".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    assert!(ui.notices().is_empty());
    let md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert!(!md.contains("Offline memo"));
}

#[test]
fn d5_previous_exported_obsidian_note_reloaded_from_disk_mirrors_remove() {
    let data = TempDir::new("prev-obs-data");
    let path_dir = TempDir::new("prev-obs-path");
    let _bin = create_fake_npm_cli_dir(path_dir.path(), CliKind::Obsidian);

    let prev_id = NoteId("20261129-100000".to_string());
    let t1 = ts_kst(10, 5);
    let mut prev = NoteRecord::new(
        prev_id.clone(),
        "RTT 2026-11-29 10:00".to_string(),
        ts_kst(10, 0),
        obsidian_export(),
    );
    prev.push_keynotes(vec![Keynote {
        at: t1,
        text: "Old exported pin".to_string(),
        kind: KeynoteKind::Pinned,
    }]);
    prev.export.remote_handle = Some("RTT/RTT 2026-11-29 1000.md".to_string());
    prev.export.exported_blocks = 0;
    prev.export.exported_items_in_block = 1;
    prev.ended = true;
    save_note(data.path(), &prev, kst()).unwrap();

    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_prog, args| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.5.0\n");
        }
        if args.starts_with(&["notes".to_string(), "replace".to_string()]) {
            return ok_out(r#"{"ok":true,"replaced":1}"#);
        }
        panic!("unexpected args: {args:?}");
    });

    let service = NotesService::start_with_runner(
        data.path().to_path_buf(),
        shared_settings(NotesExport::Off),
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(path_dir.path().as_os_str().to_os_string()),
    );

    service.send(NoteEvent::ItemRemoved {
        id: prev_id.clone(),
        at: t1,
        text: "Old exported pin".to_string(),
    });
    assert!(service.wait_idle(TEST_HANG_GUARD));
    service.shutdown(TEST_HANG_GUARD);

    let calls: Vec<Vec<String>> = runner
        .calls()
        .into_iter()
        .map(|c| c.args)
        .filter(|a| a != &["--version"])
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0],
        vec![
            "notes",
            "replace",
            "--vault",
            "vault-1",
            "--json",
            "--find",
            "- 10:05 \u{2605} Old exported pin",
            "--replace",
            "",
            "--",
            "RTT/RTT 2026-11-29 1000.md",
        ]
    );
    assert!(ui.notices().is_empty());

    let reloaded = load_note_from_path(&note_json_path(data.path(), &prev_id)).unwrap();
    assert!(reloaded.blocks.is_empty());
    assert_eq!(reloaded.export.exported_blocks, 0);
    assert_eq!(reloaded.export.exported_items_in_block, 0);
}

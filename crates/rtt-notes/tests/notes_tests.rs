//! Integration and unit tests for `rtt-notes` (`notes-plan` NT-5, NT-6, NT-7, NI-2).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Generous hang guard timeout for deterministic synchronization waits.
const TEST_HANG_GUARD: Duration = Duration::from_secs(30);

use rtt_core::{
    DestinationLister, ExportState, Keynote, NoteEvent, NoteId, NoteSink, NotesExport,
    NotesSettings, SharedNotesSettings, Timestamp, UiSink, UiUpdate,
};
use rtt_notes::{
    filename_safe_title, find_cli, format_export_notice, format_notion_list_problem,
    format_obsidian_list_problem, load_note_from_path, note_json_path, note_md_path,
    parse_json_cli_output, render_local_markdown, sanitize_error_message, split_chunks, CliError,
    CliKind, CliOutput, CliRunner, NoteRecord, NotesService, SystemCliRunner, UtcOffset,
    CLI_TIMEOUT, KEY_POINTS_HEADING, MAX_ERROR_CHARS, OBSIDIAN_MAX_CHUNK_CHARS,
    PROBLEM_NOTION_NOT_FOUND, PROBLEM_OBSIDIAN_NOT_FOUND, SUMMARY_HEADING_PREFIX, VERSION_TIMEOUT,
};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-notes-test-{label}-{}-{seq}",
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

    fn export_states(&self) -> Vec<ExportState> {
        self.updates
            .lock()
            .unwrap()
            .iter()
            .filter_map(|u| match u {
                UiUpdate::NotesExport(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    fn wait_for<F>(&self, predicate: F, timeout: Duration) -> bool
    where
        F: Fn(&[UiUpdate]) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut guard = self.updates.lock().unwrap();
        while !predicate(&guard) {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next, _) = self
                .notify
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .unwrap();
            guard = next;
        }
        true
    }

    fn wait_for_export_state<F>(&self, predicate: F, timeout: Duration) -> bool
    where
        F: Fn(&ExportState) -> bool,
    {
        self.wait_for(
            |updates| {
                updates.iter().any(|u| match u {
                    UiUpdate::NotesExport(state) => predicate(state),
                    _ => false,
                })
            },
            timeout,
        )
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
    program: PathBuf,
    args: Vec<String>,
    file_content: Option<String>,
    timeout: Duration,
}

type FakeResponder =
    Box<dyn Fn(&Path, &[String], Option<&str>) -> Result<CliOutput, CliError> + Send + Sync>;

struct FakeCliRunner {
    calls: Mutex<Vec<RecordedCall>>,
    responder: FakeResponder,
}

impl FakeCliRunner {
    fn new<F>(f: F) -> Arc<Self>
    where
        F: Fn(&Path, &[String], Option<&str>) -> Result<CliOutput, CliError>
            + Send
            + Sync
            + 'static,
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
        timeout: Duration,
    ) -> Result<CliOutput, CliError> {
        let file_content = args
            .iter()
            .position(|a| a == "--file")
            .and_then(|idx| args.get(idx + 1))
            .and_then(|p| fs::read_to_string(p).ok());

        self.calls.lock().unwrap().push(RecordedCall {
            program: program.to_path_buf(),
            args: args.to_vec(),
            file_content: file_content.clone(),
            timeout,
        });

        (self.responder)(program, args, file_content.as_deref())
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

fn strip_local_title(md: &str) -> String {
    let normalized = md.replace("\r\n", "\n");
    let after_first = normalized
        .split_once('\n')
        .map_or("", |(_, rest)| rest)
        .trim_start_matches('\n');
    after_first.trim_end_matches('\n').to_string()
}

fn ts_utc(hour: u8, minute: u8) -> Timestamp {
    // 2026-11-27T00:00:00Z in Unix seconds = 1795737600
    let base_secs: i64 = 1_795_737_600;
    let secs = base_secs + i64::from(hour) * 3600 + i64::from(minute) * 60;
    Timestamp::from_millis(secs * 1_000)
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

// ============================================================================
// NT-5: Local files, N-X3 formatting, Keynote -> Summary -> Keynote, body parity
// ============================================================================

#[test]
fn nt5_local_markdown_json_and_remote_body_parity() {
    let data = TempDir::new("nt5-data");
    let fake_path_dir = TempDir::new("nt5-path");
    let _obs_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Obsidian);

    let sent_chunks: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_chunks_clone = Arc::clone(&sent_chunks);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let content_idx = args.iter().position(|a| a == "--content").unwrap() + 1;
            sent_chunks_clone
                .lock()
                .unwrap()
                .push(args[content_idx].clone());
            return ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-27 1400.md"}"#);
        }
        if args.starts_with(&["notes".to_string(), "append".to_string()]) {
            let text = args.last().unwrap().clone();
            sent_chunks_clone.lock().unwrap().push(text);
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected CLI call: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "vault-1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        kst(),
        runner,
        Some(OsString::from(fake_path_dir.path())),
    );

    let id = NoteId("20261127-140000".to_string());
    // 05:00 UTC == 14:00 KST (+09:00)
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 14:00".to_string(),
        started_at: ts_utc(5, 0),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: ts_utc(5, 2),
                text: "Target release date moved to Dec 4".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: ts_utc(5, 2),
                text: "API budget capped at 25 USD".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
        ],
    });
    // Consecutive keynotes merge into the same Keynotes block without repeating `## Key points`.
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(5, 5),
            text: "QA signoff owns checklist".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    // Summary with `##` headings and fenced code block containing `##`.
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(5, 10),
        markdown: "## Overview\nAligned on Dec 4.\n\n```sh\n## keep comment\necho ok\n```\n\n## Actions\n- Finalize notes".to_string(),
    });
    // Keynotes after Summary must start a NEW `## Key points` heading!
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(5, 14),
            text: "Follow-up sync booked for Monday".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(ui.wait_for_export_state(
        |s| matches!(s, ExportState::Saved { target } if target == "Obsidian · Personal"),
        TEST_HANG_GUARD
    ));
    svc.shutdown(TEST_HANG_GUARD);

    let md = fs::read_to_string(note_md_path(data.path(), &id)).expect("read local md");
    let expected_md = "\
# RTT 2026-11-27 14:00

## Key points
- 14:02 Target release date moved to Dec 4
- 14:02 API budget capped at 25 USD
- 14:05 QA signoff owns checklist

## Summary · 14:10
### Overview
Aligned on Dec 4.

```sh
## keep comment
echo ok
```

### Actions
- Finalize notes

## Key points
- 14:14 Follow-up sync booked for Monday
";
    assert_eq!(md, expected_md);

    // Local body (minus `# {title}`) must equal remote chunks joined in order.
    let joined_remote = sent_chunks.lock().unwrap().join("\n");
    assert_eq!(strip_local_title(&md), joined_remote);
    assert_eq!(md.matches(KEY_POINTS_HEADING).count(), 2);
    assert_eq!(md.matches(SUMMARY_HEADING_PREFIX).count(), 1);

    // JSON record captures blocks, ended flag, and export cursor cleanly.
    let rec = load_note_from_path(&note_json_path(data.path(), &id)).expect("read local json");
    assert_eq!(rec.title, "RTT 2026-11-27 14:00");
    assert_eq!(rec.blocks.len(), 3);
    assert!(rec.ended);
    assert!(!rec.has_pending_export());
    assert_eq!(
        rec.export.remote_handle.as_deref(),
        Some("RTT/RTT 2026-11-27 1400.md")
    );
    assert!(ui.notices().is_empty());
    assert_eq!(
        ui.export_states().last(),
        Some(&ExportState::Saved {
            target: "Obsidian · Personal".to_string()
        })
    );
}

#[test]
fn nt5_empty_note_with_no_keynotes_or_summary_writes_no_files() {
    let data = TempDir::new("nt5-empty");
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Off,
    });
    let ui = Arc::new(RecordingUiSink::default());
    let runner = FakeCliRunner::new(|_, _, _| panic!("no CLI call expected"));
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::new()),
    );

    let id = NoteId("20261127-120000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 12:00".to_string(),
        started_at: ts_utc(12, 0),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![],
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    assert!(!note_json_path(data.path(), &id).exists());
    assert!(!note_md_path(data.path(), &id).exists());
}

// ============================================================================
// NT-6: Obsidian & Notion args, handles, 8000-char split, collision, retries, N-C6
// ============================================================================

#[test]
fn nt6_obsidian_collision_fallback_handle_and_8000_char_split() {
    let data = TempDir::new("nt6-obs");
    let fake_path_dir = TempDir::new("nt6-obs-path");
    let _obs_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Obsidian);

    let create_attempts = Arc::new(Mutex::new(0usize));
    let create_attempts_c = Arc::clone(&create_attempts);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let mut n = create_attempts_c.lock().unwrap();
            *n += 1;
            if *n == 1 {
                return err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"ALREADY_EXISTS","message":"Note already exists"}}"#,
                );
            }
            // Omit `rel_path` on success to test fallback `<folder>/<title>.md`.
            return ok_out(r#"{"ok":true}"#);
        }
        if args.starts_with(&["notes".to_string(), "append".to_string()]) {
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected args: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "v-work".to_string(),
            vault_name: "Work".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(OsString::from(fake_path_dir.path())),
    );

    let id = NoteId("20261127-093000".to_string());
    assert_eq!(
        filename_safe_title("RTT 2026-11-27 09:30"),
        "RTT 2026-11-27 0930"
    );
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 09:30".to_string(),
        started_at: ts_utc(9, 30),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(9, 31),
            text: "First point".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });

    // Build a > 17,000-char multi-line summary so Obsidian splits into 3 chunks <= 8,000 chars.
    let mut big_lines = Vec::new();
    big_lines.push("## Long Summary".to_string());
    for i in 0..220 {
        big_lines.push(format!(
            "- Item {i:03}: fabricated summary line with sufficient length for chunking test."
        ));
    }
    let big_summary = big_lines.join("\n");
    assert!(big_summary.chars().count() > OBSIDIAN_MAX_CHUNK_CHARS * 2);

    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(9, 40),
        markdown: big_summary,
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(ui.wait_for_export_state(
        |s| matches!(s, ExportState::Saved { target } if target == "Obsidian · Work"),
        TEST_HANG_GUARD
    ));
    svc.shutdown(TEST_HANG_GUARD);

    let calls = runner.calls();
    let create_calls: Vec<&RecordedCall> = calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "create".to_string()])
        })
        .collect();
    assert_eq!(create_calls.len(), 2);
    assert_eq!(create_calls[0].args.last().unwrap(), "RTT 2026-11-27 0930");
    assert_eq!(
        create_calls[1].args.last().unwrap(),
        "RTT 2026-11-27 0930 (2)"
    );
    assert!(create_calls[1].args.contains(&"--tags".to_string()));
    assert!(create_calls[1].args.contains(&"rtt".to_string()));
    assert!(create_calls[1].args.contains(&"--folder".to_string()));
    assert!(create_calls[1].args.contains(&"RTT".to_string()));
    assert!(create_calls[1].args.contains(&"--vault".to_string()));
    assert!(create_calls[1].args.contains(&"v-work".to_string()));

    let append_calls: Vec<&RecordedCall> = calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "append".to_string()])
        })
        .collect();
    assert!(append_calls.len() >= 3);
    for call in &append_calls {
        let len = call.args.len();
        assert_eq!(call.args[len - 2], "RTT/RTT 2026-11-27 0930 (2).md");
        assert!(call.args[len - 1].chars().count() <= OBSIDIAN_MAX_CHUNK_CHARS);
        assert_eq!(call.timeout, CLI_TIMEOUT);
    }

    // Reconstruct remote stream and verify exact parity with local Markdown body.
    let mut remote_chunks = Vec::new();
    let first_content_idx = create_calls[1]
        .args
        .iter()
        .position(|a| a == "--content")
        .unwrap()
        + 1;
    remote_chunks.push(create_calls[1].args[first_content_idx].clone());
    for call in &append_calls {
        remote_chunks.push(call.args.last().unwrap().clone());
    }
    let local_md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert_eq!(strip_local_title(&local_md), remote_chunks.join("\n"));

    let rec = load_note_from_path(&note_json_path(data.path(), &id)).unwrap();
    assert_eq!(
        rec.export.remote_handle.as_deref(),
        Some("RTT/RTT 2026-11-27 0930 (2).md")
    );
    assert!(!rec.has_pending_export());
    assert!(ui.notices().is_empty());
}

#[test]
fn nt6_notion_args_handle_fallbacks_and_temp_file_cleanup() {
    for (case_name, create_json, expected_handle) in [
        ("top_level_id", r#"{"ok":true,"id":"pg-101"}"#, "pg-101"),
        (
            "nested_page_id",
            r#"{"ok":true,"page":{"id":"pg-202"}}"#,
            "pg-202",
        ),
        ("fallback_title", r#"{"ok":true}"#, "RTT 2026-11-27 11:00"),
    ] {
        let data = TempDir::new(&format!("nt6-not-{case_name}"));
        let fake_path_dir = TempDir::new(&format!("nt6-not-path-{case_name}"));
        let _not_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Notion);

        let create_resp = create_json.to_string();
        let temp_paths: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let temp_paths_c = Arc::clone(&temp_paths);

        let runner = FakeCliRunner::new(move |_prog, args, file_content| {
            if args == ["--version"] {
                return ok_out("notion 0.4.8\n");
            }
            let file_idx = args.iter().position(|a| a == "--file").unwrap() + 1;
            let file_path = PathBuf::from(&args[file_idx]);
            assert!(file_path.exists(), "temp file must exist during CLI call");
            assert!(file_content.is_some());
            temp_paths_c.lock().unwrap().push(file_path);

            if args.starts_with(&["pages".to_string(), "create".to_string()]) {
                return ok_out(&create_resp);
            }
            if args.starts_with(&["pages".to_string(), "append".to_string()]) {
                return ok_out(r#"{"ok":true}"#);
            }
            panic!("unexpected args: {args:?}");
        });

        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            review: true,
            export: NotesExport::Notion {
                parent: "parent-99".to_string(),
                parent_title: "Meeting Hub".to_string(),
                review_db: None,
                review_db_title: None,
            },
        });
        let ui = Arc::new(RecordingUiSink::default());
        let svc = NotesService::start_with_runner(
            data.path().to_path_buf(),
            settings,
            Arc::clone(&ui) as Arc<dyn UiSink>,
            UtcOffset::UTC,
            Arc::clone(&runner) as Arc<dyn CliRunner>,
            Some(OsString::from(fake_path_dir.path())),
        );

        let id = NoteId("20261127-110000".to_string());
        svc.send(NoteEvent::Started {
            id: id.clone(),
            title: "RTT 2026-11-27 11:00".to_string(),
            started_at: ts_utc(11, 0),
        });
        svc.send(NoteEvent::Keynotes {
            id: id.clone(),
            items: vec![Keynote {
                at: ts_utc(11, 1),
                text: "First Notion item".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            }],
        });
        svc.send(NoteEvent::Summary {
            id: id.clone(),
            at: ts_utc(11, 5),
            markdown: "## Overview\nAll settled.".to_string(),
        });
        svc.send(NoteEvent::Ended { id: id.clone() });
        assert!(svc.wait_idle(TEST_HANG_GUARD));
        assert!(ui.wait_for_export_state(
            |s| matches!(s, ExportState::Saved { target } if target == "Notion · Meeting Hub"),
            TEST_HANG_GUARD
        ));
        svc.shutdown(TEST_HANG_GUARD);

        let calls = runner.calls();
        let create_calls: Vec<&RecordedCall> = calls
            .iter()
            .filter(|c| {
                c.args
                    .starts_with(&["pages".to_string(), "create".to_string()])
            })
            .collect();
        assert_eq!(create_calls.len(), 1);
        assert!(create_calls[0].args.contains(&"--parent".to_string()));
        assert!(create_calls[0].args.contains(&"parent-99".to_string()));
        assert!(create_calls[0].args.contains(&"--title".to_string()));
        assert!(create_calls[0]
            .args
            .contains(&"RTT 2026-11-27 11:00".to_string()));

        let append_calls: Vec<&RecordedCall> = calls
            .iter()
            .filter(|c| {
                c.args
                    .starts_with(&["pages".to_string(), "append".to_string()])
            })
            .collect();
        assert_eq!(append_calls.len(), 1);
        assert_eq!(append_calls[0].args.last().unwrap(), expected_handle);

        // Every temp file must be deleted after the CLI call.
        for p in temp_paths.lock().unwrap().iter() {
            assert!(!p.exists(), "temp file was not cleaned up: {}", p.display());
        }

        // Joined temp file contents must equal local body.
        let remote_joined = [
            create_calls[0].file_content.clone().unwrap(),
            append_calls[0].file_content.clone().unwrap(),
        ]
        .join("\n");
        let local_md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
        assert_eq!(strip_local_title(&local_md), remote_joined);

        let rec = load_note_from_path(&note_json_path(data.path(), &id)).unwrap();
        assert_eq!(rec.export.remote_handle.as_deref(), Some(expected_handle));
        assert_eq!(
            ui.export_states().last(),
            Some(&ExportState::Saved {
                target: "Notion · Meeting Hub".to_string()
            })
        );
    }
}

#[test]
fn nt6_retry_preserves_cursor_no_duplicates_single_nc6_and_mid_note_target_pinning() {
    let data = TempDir::new("nt6-retry");
    let fake_path_dir = TempDir::new("nt6-retry-path");
    let _obs_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Obsidian);

    // Script:
    // 1. create succeeds
    // 2. first append fails (emits N-C6 once)
    // 3. second append attempt fails again (must NOT emit second N-C6)
    // 4. subsequent appends succeed (resumes from saved cursor with no duplicates)
    let outcomes: Arc<Mutex<VecDeque<Result<CliOutput, CliError>>>> =
        Arc::new(Mutex::new(VecDeque::from([
            ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-27 1000.md"}"#),
            err_out(
                1,
                r#"{"ok":false,"error":{"code":"IO_ERR","message":"Disk busy try again"}}"#,
            ),
            err_out(
                1,
                r#"{"ok":false,"error":{"code":"IO_ERR","message":"Still busy"}}"#,
            ),
            ok_out(r#"{"ok":true}"#),
            ok_out(r#"{"ok":true}"#),
        ])));
    let outcomes_c = Arc::clone(&outcomes);
    let appended_texts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let appended_c = Arc::clone(&appended_texts);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        let next = outcomes_c
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted outcome");
        if next.as_ref().is_ok_and(|o| o.exit_code == Some(0)) {
            if args.starts_with(&["notes".to_string(), "create".to_string()]) {
                let idx = args.iter().position(|a| a == "--content").unwrap() + 1;
                appended_c.lock().unwrap().push(args[idx].clone());
            } else if args.starts_with(&["notes".to_string(), "append".to_string()]) {
                appended_c
                    .lock()
                    .unwrap()
                    .push(args.last().unwrap().clone());
            }
        }
        next
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "MainVault".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings.clone(),
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path_dir.path())),
    );

    let id = NoteId("20261127-100000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 10:00".to_string(),
        started_at: ts_utc(10, 0),
    });
    // Change settings export mid-note: this note MUST stay pinned to Obsidian · MainVault (3.4).
    settings.set_export(NotesExport::Off);

    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(10, 1),
            text: "Batch one".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    // Triggers failure #1 -> Pending + N-C6 notice
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(10, 2),
            text: "Batch two".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    // Triggers failure #2 -> Pending, NO second notice
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(10, 5),
        markdown: "## Overview\nFinal check.".to_string(),
    });
    // Triggers retry on Ended -> sends remaining Batch two AND Summary with zero duplicates -> Saved
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(ui.wait_for_export_state(
        |s| matches!(s, ExportState::Saved { target } if target == "Obsidian · MainVault"),
        TEST_HANG_GUARD
    ));
    svc.shutdown(TEST_HANG_GUARD);

    // Exactly one N-C6 notice for this note.
    let notices = ui.notices();
    assert_eq!(
        notices,
        vec![format_export_notice(
            "Obsidian · MainVault",
            "Disk busy try again"
        )]
    );
    assert_eq!(
        notices[0],
        "Could not export notes to Obsidian · MainVault: Disk busy try again"
    );

    // Export states observed Pending and ultimately Saved.
    let states = ui.export_states();
    assert!(states.iter().any(|s| matches!(
        s,
        ExportState::Pending { target, message }
        if target == "Obsidian · MainVault" && message == "Disk busy try again"
    )));
    assert_eq!(
        states.last(),
        Some(&ExportState::Saved {
            target: "Obsidian · MainVault".to_string()
        })
    );

    // Only successful payloads joined match local body with zero duplicates!
    let local_md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    assert_eq!(
        strip_local_title(&local_md),
        appended_texts.lock().unwrap().join("\n")
    );
}

#[test]
fn nt6_startup_retry_replays_recent_pending_and_skips_notes_older_than_7_days() {
    let data = TempDir::new("nt6-startup");
    let fake_path_dir = TempDir::new("nt6-startup-path");
    let _obs_bin = create_fake_npm_cli_dir(fake_path_dir.path(), CliKind::Obsidian);

    let target = NotesExport::Obsidian {
        vault: "v1".to_string(),
        vault_name: "Personal".to_string(),
        folder: "RTT".to_string(),
    };

    // Seed two pending notes on disk: one recent, one 10 days old.
    let recent_id = NoteId("20261126-150000".to_string());
    let mut recent = NoteRecord::new(
        recent_id.clone(),
        "RTT 2026-11-26 15:00".to_string(),
        ts_utc(15, 0),
        target.clone(),
    );
    recent.push_keynotes(vec![Keynote {
        at: ts_utc(15, 1),
        text: "Pending recent point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    recent.export.failure_notified = true;
    rtt_notes::save_note(data.path(), &recent, UtcOffset::UTC).unwrap();

    let old_id = NoteId("20261110-080000".to_string());
    let mut old = NoteRecord::new(
        old_id.clone(),
        "RTT 2026-11-10 08:00".to_string(),
        ts_utc(8, 0),
        target,
    );
    old.push_keynotes(vec![Keynote {
        at: ts_utc(8, 1),
        text: "Stale pending point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    old.export.failure_notified = true;
    rtt_notes::save_note(data.path(), &old, UtcOffset::UTC).unwrap();

    // Set old JSON file mtime to 10 days ago.
    let old_json_path = note_json_path(data.path(), &old_id);
    let ten_days_ago = SystemTime::now() - Duration::from_secs(10 * 24 * 60 * 60);
    File::options()
        .write(true)
        .open(&old_json_path)
        .unwrap()
        .set_modified(ten_days_ago)
        .unwrap();

    let created_titles: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let created_c = Arc::clone(&created_titles);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let title = args.last().unwrap().clone();
            created_c.lock().unwrap().push(title.clone());
            return ok_out(&format!(r#"{{"ok":true,"rel_path":"RTT/{title}.md"}}"#));
        }
        panic!("unexpected args: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Off,
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path_dir.path())),
    );
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    // Recent note was exported on startup; old note (>7 days) was skipped.
    assert_eq!(
        *created_titles.lock().unwrap(),
        vec!["RTT 2026-11-26 1500".to_string()]
    );
    let recent_after = load_note_from_path(&note_json_path(data.path(), &recent_id)).unwrap();
    assert!(!recent_after.has_pending_export());
    let old_after = load_note_from_path(&old_json_path).unwrap();
    assert!(old_after.has_pending_export());

    // Startup retry must not emit UiUpdate::NotesExport for inactive historical notes.
    assert!(ui.export_states().is_empty());
    assert!(ui.notices().is_empty());
}

// ============================================================================
// NT-7: CLI discovery, DestinationLister parsing, and real SystemCliRunner tests
// ============================================================================

#[test]
fn nt7_cli_discovery_npm_layout_order_and_version_rejection() {
    let dir_bad = TempDir::new("nt7-bad");
    let dir_npm = TempDir::new("nt7-npm");
    let dir_direct = TempDir::new("nt7-direct");

    // Put a decoy notion binary in `dir_bad` (wrong --version output, e.g. desktop app),
    // and a .cmd wrapper that must never be picked.
    let exe_not = CliKind::Notion.executable_names()[0];
    let bad_notion = dir_bad.path().join(exe_not);
    fs::write(&bad_notion, b"decoy").unwrap();
    fs::write(dir_bad.path().join("notion.cmd"), b"@echo off").unwrap();

    // Put both npm layout and direct binary in `dir_npm` -> npm layout MUST win first.
    let npm_notion = create_fake_npm_cli_dir(dir_npm.path(), CliKind::Notion);
    let direct_in_npm = dir_npm.path().join(exe_not);
    fs::write(&direct_in_npm, b"direct").unwrap();

    // Put direct obsidian binary in `dir_direct`.
    let exe_obs = CliKind::Obsidian.executable_names()[0];
    let direct_obs = dir_direct.path().join(exe_obs);
    fs::write(&direct_obs, b"obs").unwrap();

    let joined_path =
        std::env::join_paths([dir_bad.path(), dir_npm.path(), dir_direct.path()]).unwrap();

    let bad_notion_c = bad_notion.clone();
    let npm_notion_c = npm_notion.clone();
    let direct_obs_c = direct_obs.clone();

    let runner = FakeCliRunner::new(move |prog, args, _file| {
        assert_eq!(args, &["--version"]);
        if prog == bad_notion_c {
            return ok_out("Notion Desktop 3.1.0\n");
        }
        if prog == npm_notion_c {
            return ok_out("notion 0.4.8\n");
        }
        if prog == direct_obs_c {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        err_out(1, "")
    });

    assert_eq!(
        find_cli(CliKind::Notion, &joined_path, runner.as_ref()),
        Some(npm_notion)
    );
    assert_eq!(
        find_cli(CliKind::Obsidian, &joined_path, runner.as_ref()),
        Some(direct_obs)
    );

    // Ensure .cmd was never executed and --version used VERSION_TIMEOUT (5s).
    for call in runner.calls() {
        assert!(!call
            .program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd")));
        assert_eq!(call.timeout, VERSION_TIMEOUT);
    }
}

#[test]
fn nt7_cli_cache_reuses_verified_path_and_reprobes_if_removed() {
    let data = TempDir::new("nt7-cache-data");
    let dir_first = TempDir::new("nt7-cache-first");
    let dir_second = TempDir::new("nt7-cache-second");
    let first_bin = create_fake_npm_cli_dir(dir_first.path(), CliKind::Obsidian);
    let second_bin = create_fake_npm_cli_dir(dir_second.path(), CliKind::Obsidian);
    let joined_path = std::env::join_paths([dir_first.path(), dir_second.path()]).unwrap();

    let version_calls = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let version_calls_c = Arc::clone(&version_calls);

    let runner = FakeCliRunner::new(move |prog, args, _file| {
        if args == ["--version"] {
            version_calls_c.lock().unwrap().push(prog.to_path_buf());
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            return ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-27 1800.md"}"#);
        }
        if args.starts_with(&["notes".to_string(), "append".to_string()]) {
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected args: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::new(RecordingUiSink::default()),
        UtcOffset::UTC,
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(joined_path),
    );

    let id = NoteId("20261127-180000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 18:00".to_string(),
        started_at: ts_utc(18, 0),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(18, 1),
            text: "Point one".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(18, 2),
            text: "Point two".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    // Two export events should only have probed `--version` once.
    assert_eq!(*version_calls.lock().unwrap(), vec![first_bin.clone()]);

    // Remove the cached binary: the next export must re-probe and pick `second_bin`.
    fs::remove_file(&first_bin).unwrap();
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(18, 3),
            text: "Point three".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    assert_eq!(*version_calls.lock().unwrap(), vec![first_bin, second_bin]);
}

#[test]
fn nt5_summary_first_and_repeated_summaries_match_local_body() {
    let data = TempDir::new("nt5-sumfirst");
    let fake_path = TempDir::new("nt5-sumfirst-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let sent_chunks: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_c = Arc::clone(&sent_chunks);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let idx = args.iter().position(|a| a == "--content").unwrap() + 1;
            sent_c.lock().unwrap().push(args[idx].clone());
            return ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-27 1300.md"}"#);
        }
        if args.starts_with(&["notes".to_string(), "append".to_string()]) {
            sent_c.lock().unwrap().push(args.last().unwrap().clone());
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected args: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: false,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Docs".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path.path())),
    );

    let id = NoteId("20261127-130000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 13:00".to_string(),
        started_at: ts_utc(13, 0),
    });
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(13, 5),
        markdown: "## Overview\nFirst summary.".to_string(),
    });
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(13, 15),
        markdown: "## Overview\nSecond summary.".to_string(),
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(ui.wait_for_export_state(
        |s| matches!(s, ExportState::Saved { target } if target == "Obsidian · Docs"),
        TEST_HANG_GUARD
    ));
    svc.shutdown(TEST_HANG_GUARD);

    let local_md = fs::read_to_string(note_md_path(data.path(), &id)).unwrap();
    let expected = "\
# RTT 2026-11-27 13:00

## Summary · 13:05
### Overview
First summary.

## Summary · 13:15
### Overview
Second summary.
";
    assert_eq!(local_md, expected);
    assert_eq!(
        strip_local_title(&local_md),
        sent_chunks.lock().unwrap().join("\n")
    );
}

#[test]
fn nt6_json_ok_false_and_fallback_exit_code_never_leak_stderr() {
    let ok_false = CliOutput {
        exit_code: Some(0),
        stdout: r#"{"ok":false,"error":{"code":"RATE_LIMIT","message":"Too many requests"}}"#
            .to_string(),
        stderr: "secret note body must never appear".to_string(),
    };
    let fail = parse_json_cli_output("notion pages append", &ok_false).unwrap_err();
    assert_eq!(fail.code.as_deref(), Some("RATE_LIMIT"));
    assert_eq!(fail.message, "Too many requests");

    let non_json_err = CliOutput {
        exit_code: Some(2),
        stdout: String::new(),
        stderr: "clap usage echoing private text".to_string(),
    };
    let fail2 = parse_json_cli_output("obsidian notes append", &non_json_err).unwrap_err();
    assert_eq!(fail2.code, None);
    assert_eq!(fail2.message, "exit code 2");
    assert!(!fail2.message.contains("private"));
}

#[test]
fn nt6_shutdown_flushes_all_local_writes_before_export_deadline() {
    let data = TempDir::new("nt6-shutdown");
    let fake_path = TempDir::new("nt6-shutdown-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let runner = FakeCliRunner::new(|_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        ok_out(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-27 1700.md"}"#)
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::new(RecordingUiSink::default()),
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path.path())),
    );

    let id = NoteId("20261127-170000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "RTT 2026-11-27 17:00".to_string(),
        started_at: ts_utc(17, 0),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(17, 1),
            text: "Saved locally even during fast shutdown".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    // Even with a zero export deadline, shutdown must flush every queued local write first.
    svc.shutdown(Duration::ZERO);

    let md = fs::read_to_string(note_md_path(data.path(), &id)).expect("local md flushed");
    assert!(md.contains("Saved locally even during fast shutdown"));
    let rec = load_note_from_path(&note_json_path(data.path(), &id)).expect("local json flushed");
    assert!(rec.ended);
}

#[test]
fn nt7_destination_lister_filters_and_formats_nc12_problems() {
    let data = TempDir::new("nt7-list-data");
    let fake_path = TempDir::new("nt7-list-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);
    let _not = create_fake_npm_cli_dir(fake_path.path(), CliKind::Notion);

    let runner = FakeCliRunner::new(|prog, args, _file| {
        let name = prog.file_name().unwrap().to_string_lossy().to_lowercase();
        if args == ["--version"] {
            if name.contains("obsidian") {
                return ok_out("bitefoundry-obsidian 0.4.8\n");
            }
            return ok_out("notion 0.4.8\n");
        }
        if args == ["vaults", "list", "--json"] {
            return ok_out(
                r#"[
                    {"id":"v-a","name":"Alpha","exists":true},
                    {"id":"v-gone","name":"Missing","exists":false},
                    {"id":"v-b","name":"Beta","exists":true}
                ]"#,
            );
        }
        if args == ["pages", "list", "--json", "--limit", "100"] {
            return ok_out(
                r#"{
                    "ok": true,
                    "pages": [
                        {"id":"p-1","title":"Weekly Notes","archived":false},
                        {"id":"p-old","title":"Archived Hub","archived":true},
                        {"id":"p-2","title":"Project Log","archived":false}
                    ]
                }"#,
            );
        }
        panic!("unexpected call: {prog:?} {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Off,
    });
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings.clone(),
        Arc::new(RecordingUiSink::default()),
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path.path())),
    );
    let (items, problems) = svc.list();
    svc.shutdown(TEST_HANG_GUARD);

    assert!(problems.is_empty());
    assert_eq!(items.len(), 4);
    assert_eq!(
        items[0].export,
        NotesExport::Obsidian {
            vault: "v-a".to_string(),
            vault_name: "Alpha".to_string(),
            folder: "RTT".to_string()
        }
    );
    assert_eq!(items[0].label, "Obsidian · Alpha");
    assert_eq!(
        items[1].export,
        NotesExport::Obsidian {
            vault: "v-b".to_string(),
            vault_name: "Beta".to_string(),
            folder: "RTT".to_string()
        }
    );
    assert_eq!(
        items[2].export,
        NotesExport::Notion {
            parent: "p-1".to_string(),
            parent_title: "Weekly Notes".to_string(),
            review_db: None,
            review_db_title: None,
        }
    );
    assert_eq!(items[2].label, "Notion · Weekly Notes");
    assert_eq!(
        items[3].export,
        NotesExport::Notion {
            parent: "p-2".to_string(),
            parent_title: "Project Log".to_string(),
            review_db: None,
            review_db_title: None,
        }
    );

    // Missing CLIs -> N-C12 not-found problems.
    let empty_dir = TempDir::new("nt7-empty-path");
    let svc_missing = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings.clone(),
        Arc::new(RecordingUiSink::default()),
        UtcOffset::UTC,
        FakeCliRunner::new(|_, _, _| panic!("should not run")),
        Some(OsString::from(empty_dir.path())),
    );
    let (items_missing, problems_missing) = svc_missing.list();
    svc_missing.shutdown(TEST_HANG_GUARD);
    assert!(items_missing.is_empty());
    assert_eq!(
        problems_missing,
        vec![
            PROBLEM_OBSIDIAN_NOT_FOUND.to_string(),
            PROBLEM_NOTION_NOT_FOUND.to_string()
        ]
    );

    // CLI runtime failures -> N-C12 list problems with sanitized <=120-char errors.
    let long_err = "X".repeat(200);
    let long_err_c = long_err.clone();
    let failing_runner = FakeCliRunner::new(move |prog, args, _file| {
        let name = prog.file_name().unwrap().to_string_lossy().to_lowercase();
        if args == ["--version"] {
            if name.contains("obsidian") {
                return ok_out("bitefoundry-obsidian 0.4.8\n");
            }
            return ok_out("notion 0.4.8\n");
        }
        if name.contains("obsidian") {
            return err_out(
                1,
                r#"{"ok":false,"error":{"code":"ERR","message":"vault config unreadable"}}"#,
            );
        }
        err_out(
            1,
            &format!(r#"{{"ok":false,"error":{{"code":"AUTH","message":"{long_err_c}"}}}}"#),
        )
    });
    let svc_fail = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::new(RecordingUiSink::default()),
        UtcOffset::UTC,
        failing_runner,
        Some(OsString::from(fake_path.path())),
    );
    let (items_fail, problems_fail) = svc_fail.list();
    svc_fail.shutdown(TEST_HANG_GUARD);
    assert!(items_fail.is_empty());
    assert_eq!(
        problems_fail[0],
        format_obsidian_list_problem("vault config unreadable")
    );
    assert_eq!(problems_fail[1], format_notion_list_problem(&long_err));
    assert!(sanitize_error_message(&long_err).chars().count() <= MAX_ERROR_CHARS);
}

#[test]
fn nt7_split_chunks_and_render_helpers() {
    let text = "line-a\nline-b\nline-c\nline-d";
    let chunks = split_chunks(text, 13);
    assert_eq!(chunks, vec!["line-a\nline-b", "line-c\nline-d"]);
    assert_eq!(chunks.join("\n"), text);

    let single_long = "a".repeat(25);
    let parts = split_chunks(&single_long, 10);
    assert_eq!(parts, vec!["aaaaaaaaaa", "aaaaaaaaaa", "aaaaa"]);

    let rec = NoteRecord::new(
        NoteId("20261127-080000".to_string()),
        "RTT 2026-11-27 08:00".to_string(),
        ts_utc(8, 0),
        NotesExport::Off,
    );
    assert_eq!(
        render_local_markdown(&rec, UtcOffset::UTC),
        "# RTT 2026-11-27 08:00\n"
    );
}

#[test]
#[cfg(windows)]
fn nt7_system_cli_runner_success_and_timeout_without_window() {
    let runner = SystemCliRunner;

    // 1. Success case with Windows system binary `where.exe` (no window, null stdin, piped stdout).
    let out = runner
        .run(
            Path::new("where.exe"),
            &["where.exe".to_string()],
            TEST_HANG_GUARD,
        )
        .expect("where.exe should succeed");
    assert_eq!(out.exit_code, Some(0));
    assert!(
        out.stdout.to_ascii_lowercase().contains("where.exe"),
        "unexpected stdout: {}",
        out.stdout
    );

    // 2. Timeout case with Windows system binary `waitfor.exe` (local signal wait, no network).
    // Give waitfor.exe a 30s wait so it never exits naturally before the 200ms runner timeout.
    let signal_name = format!("RttNotesTimeoutTest{}", std::process::id());
    let err = runner
        .run(
            Path::new("waitfor.exe"),
            &["/T".to_string(), "30".to_string(), signal_name],
            Duration::from_millis(200),
        )
        .expect_err("waitfor.exe should hit timeout");
    assert!(matches!(err, CliError::Timeout { .. }), "got {err:?}");
}

// ============================================================================
// NI-2: Live Obsidian CLI test in an isolated temporary vault (orchestrator runs)
// ============================================================================

#[test]
#[ignore = "NI-2: invokes real bitefoundry-obsidian against a temp vault; run by orchestrator only"]
fn ni2_real_obsidian_temp_vault_create_append_and_registry_invariant() {
    let runner = SystemCliRunner;
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let bin = find_cli(CliKind::Obsidian, &path_var, &runner)
        .expect("bitefoundry-obsidian CLI must be installed on PATH for NI-2");

    let list_args = vec![
        "vaults".to_string(),
        "list".to_string(),
        "--json".to_string(),
    ];
    let vaults_before_out = runner
        .run(&bin, &list_args, Duration::from_secs(30))
        .expect("initial vaults list");
    assert_eq!(vaults_before_out.exit_code, Some(0));
    let vaults_before: serde_json::Value =
        serde_json::from_str(vaults_before_out.stdout.trim()).expect("parse vaults_before");

    let temp_vault = TempDir::new("ni2-vault");
    fs::create_dir_all(temp_vault.path().join(".obsidian")).expect("create .obsidian marker");
    let temp_data = TempDir::new("ni2-data");

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        review: true,
        export: NotesExport::Obsidian {
            vault: temp_vault.path().to_string_lossy().into_owned(),
            vault_name: "TempNI2".to_string(),
            folder: "RTT".to_string(),
        },
    });
    let ui = Arc::new(RecordingUiSink::default());
    let svc = NotesService::start(
        temp_data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
    );

    let id = NoteId("20261127-160000".to_string());
    let title = "RTT 2026-11-27 16:00";
    let expected_create_title = filename_safe_title(title);
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: title.to_string(),
        started_at: ts_utc(16, 0),
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![
            Keynote {
                at: ts_utc(16, 1),
                text: "Confirmed build pipeline baseline".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: ts_utc(16, 2),
                text: "Agreed on Friday code freeze".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
        ],
    });
    svc.send(NoteEvent::Keynotes {
        id: id.clone(),
        items: vec![Keynote {
            at: ts_utc(16, 4),
            text: "Docs update assigned to Alex".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
    });
    svc.send(NoteEvent::Summary {
        id: id.clone(),
        at: ts_utc(16, 10),
        markdown:
            "## Overview\nTeam agreed on Friday freeze.\n\n## Action items\n- Alex updates docs"
                .to_string(),
    });
    svc.send(NoteEvent::Ended { id: id.clone() });
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    let rec = load_note_from_path(&note_json_path(temp_data.path(), &id)).expect("load local json");
    let rel_path = rec
        .export
        .remote_handle
        .as_deref()
        .expect("remote_handle must be set");
    let local_md = fs::read_to_string(note_md_path(temp_data.path(), &id)).expect("read local md");
    let local_body = strip_local_title(&local_md);

    let vault_file = temp_vault.path().join(rel_path);
    let vault_raw = fs::read_to_string(&vault_file)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", vault_file.display()));

    // Check vault registration list BEFORE asserting content so registry mutation
    // is always detected.
    drop(temp_vault);
    drop(temp_data);

    let vaults_after_out = runner
        .run(&bin, &list_args, Duration::from_secs(30))
        .expect("final vaults list");
    assert_eq!(vaults_after_out.exit_code, Some(0));
    let vaults_after: serde_json::Value =
        serde_json::from_str(vaults_after_out.stdout.trim()).expect("parse vaults_after");
    assert_eq!(
        vaults_before, vaults_after,
        "Obsidian vault registry changed during NI-2!"
    );

    assert_eq!(
        ui.export_states().last(),
        Some(&ExportState::Saved {
            target: "Obsidian · TempNI2".to_string()
        })
    );

    let (vault_heading_title, vault_body) =
        extract_obsidian_heading_and_body(&vault_raw).expect("parse Obsidian note heading/body");
    assert_eq!(vault_heading_title, expected_create_title);
    assert_eq!(vault_body, local_body);
}

fn extract_obsidian_heading_and_body(raw: &str) -> Result<(String, String), String> {
    let normalized = raw.replace("\r\n", "\n");
    let after_frontmatter = if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some(after) = rest.strip_prefix("---\n") {
            after.trim_start_matches('\n')
        } else if let Some((_, after)) = rest.split_once("\n---\n") {
            after.trim_start_matches('\n')
        } else {
            normalized.as_str()
        }
    } else {
        normalized.as_str()
    };

    let (heading_line, rest_after_heading) = after_frontmatter
        .split_once('\n')
        .ok_or_else(|| format!("missing newline after heading line: {after_frontmatter:?}"))?;
    let heading_title = heading_line
        .strip_prefix("# ")
        .ok_or_else(|| format!("expected '# <title>' heading line, got: {heading_line:?}"))?;
    let body = rest_after_heading.strip_prefix('\n').ok_or_else(|| {
        format!(
            "expected a blank line after heading line {heading_line:?}, got: {rest_after_heading:?}"
        )
    })?;

    Ok((
        heading_title.to_string(),
        body.trim_end_matches('\n').to_string(),
    ))
}

#[test]
fn nt7_extract_obsidian_heading_and_body_handles_frontmatter_and_single_heading() {
    // Matches the real `bitefoundry-obsidian notes create` output format.
    let probe = "---\ncreated: 2026-11-27\n---\n\n# Probe 1600\n\n## Key points\n- a";
    assert_eq!(
        extract_obsidian_heading_and_body(probe),
        Ok(("Probe 1600".to_string(), "## Key points\n- a".to_string()))
    );

    // Frontmatter with tags and CRLF line endings.
    let with_tags =
        "---\r\ncreated: 2026-11-27\r\ntags:\r\n  - rtt\r\n---\r\n\r\n# RTT 2026-11-27 1600\r\n\r\n## Key points\r\n- 16:01 Item\r\n";
    assert_eq!(
        extract_obsidian_heading_and_body(with_tags),
        Ok((
            "RTT 2026-11-27 1600".to_string(),
            "## Key points\n- 16:01 Item".to_string()
        ))
    );

    // Without frontmatter.
    let no_fm = "# RTT 2026-11-27 1600\n\n## Key points\n- 16:01 Item\n";
    assert_eq!(
        extract_obsidian_heading_and_body(no_fm),
        Ok((
            "RTT 2026-11-27 1600".to_string(),
            "## Key points\n- 16:01 Item".to_string()
        ))
    );

    // Missing blank line after heading must fail.
    assert!(extract_obsidian_heading_and_body("# Probe 1600\n## Key points\n- a").is_err());

    // Duplicate heading or extra blank line leaves remainder different from local body.
    let dup = "---\ncreated: 2026-11-27\n---\n\n# Probe 1600\n\n# Probe 1600\n\n## Key points\n- a";
    let (_, dup_body) = extract_obsidian_heading_and_body(dup).unwrap();
    assert_ne!(dup_body, "## Key points\n- a");

    let extra_blank = "---\ncreated: 2026-11-27\n---\n\n# Probe 1600\n\n\n## Key points\n- a";
    let (_, extra_body) = extract_obsidian_heading_and_body(extra_blank).unwrap();
    assert_ne!(extra_body, "## Key points\n- a");
}

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rtt_core::{Keynote, KeynoteKind, NoteId, NotesExport, Timestamp};
use time::UtcOffset;

use super::*;
use crate::cli::CliOutput;
use crate::format::{NoteBlock, NoteExportRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordedCall {
    args: Vec<String>,
    file_path: Option<PathBuf>,
    file_existed_during_run: Option<bool>,
    file_content_during_run: Option<String>,
}

struct PinRunner {
    calls: Mutex<Vec<RecordedCall>>,
    responses: Mutex<VecDeque<Result<CliOutput, CliError>>>,
}

impl PinRunner {
    fn new(responses: Vec<Result<CliOutput, CliError>>) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            responses: Mutex::new(responses.into()),
        }
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().expect("lock").clone()
    }

    fn raw_args(&self) -> Vec<Vec<String>> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .map(|c| c.args.clone())
            .collect()
    }
}

impl CliRunner for PinRunner {
    fn run(&self, _bin: &Path, args: &[String], _timeout: Duration) -> Result<CliOutput, CliError> {
        let file_path = args
            .windows(2)
            .find(|w| w[0] == "--file")
            .map(|w| PathBuf::from(&w[1]));
        let (file_existed_during_run, file_content_during_run) = match &file_path {
            Some(path) => {
                let exists = path.is_file();
                let content = if exists {
                    std::fs::read_to_string(path).ok()
                } else {
                    None
                };
                (Some(exists), content)
            }
            None => (None, None),
        };
        self.calls.lock().expect("lock").push(RecordedCall {
            args: args.to_vec(),
            file_path,
            file_existed_during_run,
            file_content_during_run,
        });
        self.responses
            .lock()
            .expect("lock")
            .pop_front()
            .expect("pin scripted response")
    }
}

fn ok_json(stdout: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code: Some(0),
        stdout: stdout.to_string(),
        stderr: String::new(),
    })
}

fn exit_output(exit_code: Option<i32>, stdout: &str, stderr: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    })
}

fn spawn_err(kind: std::io::ErrorKind, msg: &str) -> Result<CliOutput, CliError> {
    Err(CliError::Spawn(std::io::Error::new(kind, msg)))
}

fn timeout_err() -> Result<CliOutput, CliError> {
    Err(CliError::Timeout {
        timeout: Duration::from_secs(30),
    })
}

fn wait_err(msg: &str) -> Result<CliOutput, CliError> {
    Err(CliError::Wait(std::io::Error::other(msg)))
}

fn utc() -> UtcOffset {
    UtcOffset::UTC
}

fn past_deadline() -> Option<Instant> {
    Some(
        Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now),
    )
}

fn obsidian_target_export(folder: &str) -> NotesExport {
    NotesExport::Obsidian {
        vault: "VaultA".to_string(),
        vault_name: "VaultA".to_string(),
        folder: folder.to_string(),
    }
}

fn notion_target_export() -> NotesExport {
    NotesExport::Notion {
        parent: "parent-1".to_string(),
        parent_title: "Meeting Notes".to_string(),
        review_db: None,
        review_db_title: None,
    }
}

fn sample_keynote_record(target: NotesExport) -> NoteRecord {
    // 1_700_000_000_000 ms = 2023-11-14 22:13:20 UTC -> HH:MM = 22:13
    let ts = Timestamp::from_millis(1_700_000_000_000);
    NoteRecord {
        id: NoteId("20261129-120000".to_string()),
        title: "RTT 2026-11-29 12:00".to_string(),
        started_at: ts,
        ended: false,
        blocks: vec![NoteBlock::Keynotes {
            items: vec![Keynote {
                at: ts,
                text: "Point A".to_string(),
                kind: KeynoteKind::Auto,
            }],
        }],
        export: NoteExportRecord::new(target),
    }
}

fn sample_append_record(target: NotesExport, handle: &str) -> NoteRecord {
    let ts1 = Timestamp::from_millis(1_700_000_000_000); // 22:13 UTC
    let ts2 = Timestamp::from_millis(1_700_000_060_000); // 22:14 UTC
    let mut record = NoteRecord {
        id: NoteId("20261129-120000".to_string()),
        title: "RTT 2026-11-29 12:00".to_string(),
        started_at: ts1,
        ended: false,
        blocks: vec![NoteBlock::Keynotes {
            items: vec![
                Keynote {
                    at: ts1,
                    text: "Point A".to_string(),
                    kind: KeynoteKind::Auto,
                },
                Keynote {
                    at: ts2,
                    text: "Point B".to_string(),
                    kind: KeynoteKind::Auto,
                },
            ],
        }],
        export: NoteExportRecord::new(target),
    };
    record.export.remote_handle = Some(handle.to_string());
    record.export.exported_blocks = 0;
    record.export.exported_items_in_block = 1;
    record
}

fn s(vals: &[&str]) -> Vec<String> {
    vals.iter().map(|v| (*v).to_string()).collect()
}

fn assert_temp_markdown_path(path: &Path) {
    assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .expect("temp file name");
    assert!(
        name.starts_with("rtt-notes-") && name.ends_with(".md"),
        "unexpected temp file name: {name}"
    );
}

fn assert_notion_create_call(call: &RecordedCall, expected_content: &str) {
    assert_eq!(call.args.len(), 9);
    assert_eq!(
        call.args[..7],
        s(&[
            "pages",
            "create",
            "--parent",
            "parent-1",
            "--title",
            "RTT 2026-11-29 12:00",
            "--file",
        ])
    );
    assert_eq!(call.args[8], "--json");
    let tmp_path = call.file_path.as_deref().expect("--file path recorded");
    assert_eq!(call.args[7], tmp_path.to_string_lossy());
    assert_temp_markdown_path(tmp_path);
    assert_eq!(call.file_existed_during_run, Some(true));
    assert_eq!(
        call.file_content_during_run.as_deref(),
        Some(expected_content)
    );
    assert!(
        !tmp_path.exists(),
        "temp markdown file should be removed after flush_notion returns"
    );
}

fn assert_notion_append_call(call: &RecordedCall, expected_handle: &str, expected_content: &str) {
    assert_eq!(call.args.len(), 7);
    assert_eq!(call.args[..3], s(&["pages", "append", "--file"]));
    assert_eq!(call.args[4..], s(&["--json", "--", expected_handle]));
    let tmp_path = call.file_path.as_deref().expect("--file path recorded");
    assert_eq!(call.args[3], tmp_path.to_string_lossy());
    assert_temp_markdown_path(tmp_path);
    assert_eq!(call.file_existed_during_run, Some(true));
    assert_eq!(
        call.file_content_during_run.as_deref(),
        Some(expected_content)
    );
    assert!(
        !tmp_path.exists(),
        "temp markdown file should be removed after flush_notion returns"
    );
}

// ---------------------------------------------------------------------------
// P-O1 .. P-O12: flush_obsidian
// ---------------------------------------------------------------------------

#[test]
fn p_o1_flush_obsidian_create_with_rel_path() {
    let runner = PinRunner::new(vec![ok_json(
        r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1200.md"}"#,
    )]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    record.export.last_error = Some("stale error".to_string());
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    let expected_export = NoteExportRecord {
        target: obsidian_target_export("RTT"),
        remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "create",
            "--folder",
            "RTT",
            "--vault",
            "VaultA",
            "--tags",
            "rtt",
            "--content",
            "## Key points\n- 22:13 Point A",
            "--json",
            "--",
            "RTT 2026-11-29 1200",
        ])]
    );
}

#[test]
fn p_o2_flush_obsidian_create_without_rel_path_uses_fallback() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    let expected_export = NoteExportRecord {
        target: obsidian_target_export("RTT"),
        remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "create",
            "--folder",
            "RTT",
            "--vault",
            "VaultA",
            "--tags",
            "rtt",
            "--content",
            "## Key points\n- 22:13 Point A",
            "--json",
            "--",
            "RTT 2026-11-29 1200",
        ])]
    );
}

#[test]
fn p_o3_flush_obsidian_create_collision_retries_second_title() {
    let runner = PinRunner::new(vec![
        exit_output(
            Some(1),
            r#"{"ok":false,"error":{"code":"ALREADY_EXISTS","message":"note already exists"}}"#,
            "",
        ),
        ok_json(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1200 (2).md"}"#),
    ]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    let expected_export = NoteExportRecord {
        target: obsidian_target_export("RTT"),
        remote_handle: Some("RTT/RTT 2026-11-29 1200 (2).md".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&[
                "notes",
                "create",
                "--folder",
                "RTT",
                "--vault",
                "VaultA",
                "--tags",
                "rtt",
                "--content",
                "## Key points\n- 22:13 Point A",
                "--json",
                "--",
                "RTT 2026-11-29 1200",
            ]),
            s(&[
                "notes",
                "create",
                "--folder",
                "RTT",
                "--vault",
                "VaultA",
                "--tags",
                "rtt",
                "--content",
                "## Key points\n- 22:13 Point A",
                "--json",
                "--",
                "RTT 2026-11-29 1200 (2)",
            ]),
        ]
    );
}

#[test]
fn p_o4_flush_obsidian_create_non_collision_json_failure() {
    let runner = PinRunner::new(vec![exit_output(
        Some(0),
        r#"{"ok":false,"error":{"code":"PERMISSION_DENIED","message":"vault is read-only"}}"#,
        "",
    )]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(
        outcome,
        ExportOutcome::Failed("vault is read-only".to_string())
    );
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("vault is read-only".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "create",
            "--folder",
            "RTT",
            "--vault",
            "VaultA",
            "--tags",
            "rtt",
            "--content",
            "## Key points\n- 22:13 Point A",
            "--json",
            "--",
            "RTT 2026-11-29 1200",
        ])]
    );
}

#[test]
fn p_o5_flush_obsidian_create_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(
        std::io::ErrorKind::NotFound,
        "binary missing",
    )]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("binary missing".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("binary missing".to_string()),
        }
    );
    assert!(spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "create",
            "--folder",
            "RTT",
            "--vault",
            "VaultA",
            "--tags",
            "rtt",
            "--content",
            "## Key points\n- 22:13 Point A",
            "--json",
            "--",
            "RTT 2026-11-29 1200",
        ])]
    );
}

#[test]
fn p_o6_flush_obsidian_create_timeout_error_keeps_spawn_failed_false() {
    let runner = PinRunner::new(vec![timeout_err()]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("timed out".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("timed out".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "create",
            "--folder",
            "RTT",
            "--vault",
            "VaultA",
            "--tags",
            "rtt",
            "--content",
            "## Key points\n- 22:13 Point A",
            "--json",
            "--",
            "RTT 2026-11-29 1200",
        ])]
    );
}

#[test]
fn p_o7_flush_obsidian_append_ok() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let mut record = sample_append_record(obsidian_target_export("RTT"), "RTT/existing.md");
    record.export.last_error = Some("previous err".to_string());
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    let expected_export = NoteExportRecord {
        target: obsidian_target_export("RTT"),
        remote_handle: Some("RTT/existing.md".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 2,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "append",
            "--vault",
            "VaultA",
            "--json",
            "--",
            "RTT/existing.md",
            "- 22:14 Point B",
        ])]
    );
}

#[test]
fn p_o8a_flush_obsidian_append_exit_code_1() {
    let runner = PinRunner::new(vec![exit_output(Some(1), "", "boom")]);
    let mut record = sample_append_record(obsidian_target_export("RTT"), "RTT/existing.md");
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("exit code 1".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/existing.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("exit code 1".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "append",
            "--vault",
            "VaultA",
            "--json",
            "--",
            "RTT/existing.md",
            "- 22:14 Point B",
        ])]
    );
}

#[test]
fn p_o8b_flush_obsidian_append_json_ok_false() {
    let runner = PinRunner::new(vec![exit_output(
        Some(0),
        r#"{"ok":false,"error":{"code":"LOCKED","message":"file is locked"}}"#,
        "",
    )]);
    let mut record = sample_append_record(obsidian_target_export("RTT"), "RTT/existing.md");
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("file is locked".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/existing.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("file is locked".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "append",
            "--vault",
            "VaultA",
            "--json",
            "--",
            "RTT/existing.md",
            "- 22:14 Point B",
        ])]
    );
}

#[test]
fn p_o9_flush_obsidian_append_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(
        std::io::ErrorKind::PermissionDenied,
        "access denied",
    )]);
    let mut record = sample_append_record(obsidian_target_export("RTT"), "RTT/existing.md");
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("access denied".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/existing.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("access denied".to_string()),
        }
    );
    assert!(spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "append",
            "--vault",
            "VaultA",
            "--json",
            "--",
            "RTT/existing.md",
            "- 22:14 Point B",
        ])]
    );
}

#[test]
fn p_o10_flush_obsidian_append_wait_error() {
    let runner = PinRunner::new(vec![wait_err("wait broken")]);
    let mut record = sample_append_record(obsidian_target_export("RTT"), "RTT/existing.md");
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::Failed("wait broken".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/existing.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("wait broken".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "append",
            "--vault",
            "VaultA",
            "--json",
            "--",
            "RTT/existing.md",
            "- 22:14 Point B",
        ])]
    );
}

#[test]
fn p_o11_flush_obsidian_multi_chunk_first_ok_second_fails() {
    let runner = PinRunner::new(vec![
        ok_json(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1200.md"}"#),
        exit_output(
            Some(1),
            r#"{"ok":false,"error":{"code":"DISK_FULL","message":"disk full"}}"#,
            "",
        ),
    ]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    record.blocks.push(NoteBlock::Summary {
        at: Timestamp::from_millis(1_700_000_120_000), // 22:15 UTC
        markdown: "## Done\nShipped.".to_string(),
    });
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    assert_eq!(outcome, ExportOutcome::Failed("disk full".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
            exported_blocks: 1,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("disk full".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(
        progress_snapshots,
        vec![NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
            exported_blocks: 1,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: None,
        }]
    );
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&[
                "notes",
                "create",
                "--folder",
                "RTT",
                "--vault",
                "VaultA",
                "--tags",
                "rtt",
                "--content",
                "## Key points\n- 22:13 Point A",
                "--json",
                "--",
                "RTT 2026-11-29 1200",
            ]),
            s(&[
                "notes",
                "append",
                "--vault",
                "VaultA",
                "--json",
                "--",
                "RTT/RTT 2026-11-29 1200.md",
                "\n## Summary · 22:15\n### Done\nShipped.",
            ]),
        ]
    );
}

#[test]
fn p_o11b_flush_obsidian_summary_chunk_split_preserves_summary_chars_cursor() {
    let line_a = "a".repeat(5_000);
    let line_b = "b".repeat(5_000);
    let summary_md = format!("{line_a}\n{line_b}");
    let expected_first_chunk = format!("## Summary · 22:13\n{line_a}");

    let runner = PinRunner::new(vec![
        ok_json(r#"{"ok":true,"rel_path":"RTT/RTT 2026-11-29 1200.md"}"#),
        exit_output(
            Some(1),
            r#"{"ok":false,"error":{"code":"IO_ERR","message":"write failed"}}"#,
            "",
        ),
    ]);
    let ts = Timestamp::from_millis(1_700_000_000_000);
    let mut record = NoteRecord {
        id: NoteId("20261129-120000".to_string()),
        title: "RTT 2026-11-29 12:00".to_string(),
        started_at: ts,
        ended: false,
        blocks: vec![NoteBlock::Summary {
            at: ts,
            markdown: summary_md,
        }],
        export: NoteExportRecord::new(obsidian_target_export("RTT")),
    };
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |rec| progress_snapshots.push(rec.export.clone()),
    );

    assert_eq!(outcome, ExportOutcome::Failed("write failed".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 5_019,
            failure_notified: false,
            last_error: Some("write failed".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(
        progress_snapshots,
        vec![NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: Some("RTT/RTT 2026-11-29 1200.md".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 5_019,
            failure_notified: false,
            last_error: None,
        }]
    );
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&[
                "notes",
                "create",
                "--folder",
                "RTT",
                "--vault",
                "VaultA",
                "--tags",
                "rtt",
                "--content",
                &expected_first_chunk,
                "--json",
                "--",
                "RTT 2026-11-29 1200",
            ]),
            s(&[
                "notes",
                "append",
                "--vault",
                "VaultA",
                "--json",
                "--",
                "RTT/RTT 2026-11-29 1200.md",
                &line_b,
            ]),
        ]
    );
}

#[test]
fn p_o12_flush_obsidian_deadline_already_elapsed_skips_runner() {
    let runner = PinRunner::new(vec![]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    record.export.last_error = Some("kept".to_string());
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: past_deadline(),
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_obsidian(
        &mut record,
        ObsidianTarget {
            vault: "VaultA",
            folder: "RTT",
        },
        &mut ctx,
        &mut |_| progress_count += 1,
    );

    assert_eq!(outcome, ExportOutcome::DeadlineReached);
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("kept".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(runner.raw_args(), Vec::<Vec<String>>::new());
}

// ---------------------------------------------------------------------------
// P-N1 .. P-N11: flush_notion
// ---------------------------------------------------------------------------

#[test]
fn p_n1_flush_notion_create_with_top_level_id() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true,"id":"page-id-1"}"#)]);
    let mut record = sample_keynote_record(notion_target_export());
    record.export.last_error = Some("stale".to_string());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |rec| {
        progress_snapshots.push(rec.export.clone());
    });

    let expected_export = NoteExportRecord {
        target: notion_target_export(),
        remote_handle: Some("page-id-1".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n2_flush_notion_create_with_nested_page_id() {
    let runner = PinRunner::new(vec![ok_json(
        r#"{"ok":true,"page":{"id":"nested-page-2"}}"#,
    )]);
    let mut record = sample_keynote_record(notion_target_export());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |rec| {
        progress_snapshots.push(rec.export.clone());
    });

    let expected_export = NoteExportRecord {
        target: notion_target_export(),
        remote_handle: Some("nested-page-2".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n3_flush_notion_create_without_id_uses_title_as_handle() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let mut record = sample_keynote_record(notion_target_export());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |rec| {
        progress_snapshots.push(rec.export.clone());
    });

    let expected_export = NoteExportRecord {
        target: notion_target_export(),
        remote_handle: Some("RTT 2026-11-29 12:00".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 1,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n4_flush_notion_create_json_failure() {
    let runner = PinRunner::new(vec![exit_output(
        Some(0),
        r#"{"ok":false,"error":{"code":"UNAUTHORIZED","message":"invalid notion token"}}"#,
        "",
    )]);
    let mut record = sample_keynote_record(notion_target_export());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(
        outcome,
        ExportOutcome::Failed("invalid notion token".to_string())
    );
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("invalid notion token".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n5_flush_notion_create_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(
        std::io::ErrorKind::NotFound,
        "notion missing",
    )]);
    let mut record = sample_keynote_record(notion_target_export());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(outcome, ExportOutcome::Failed("notion missing".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("notion missing".to_string()),
        }
    );
    assert!(spawn_failed);
    assert_eq!(progress_count, 0);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n6_flush_notion_create_timeout_error() {
    let runner = PinRunner::new(vec![timeout_err()]);
    let mut record = sample_keynote_record(notion_target_export());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(outcome, ExportOutcome::Failed("timed out".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("timed out".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
}

#[test]
fn p_n7_flush_notion_append_ok() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let mut record = sample_append_record(notion_target_export(), "page-id-1");
    record.export.last_error = Some("old error".to_string());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_snapshots = Vec::new();
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |rec| {
        progress_snapshots.push(rec.export.clone());
    });

    let expected_export = NoteExportRecord {
        target: notion_target_export(),
        remote_handle: Some("page-id-1".to_string()),
        exported_blocks: 0,
        exported_items_in_block: 2,
        exported_summary_chars: 0,
        failure_notified: false,
        last_error: None,
    };
    assert_eq!(outcome, ExportOutcome::UpToDate);
    assert_eq!(record.export, expected_export);
    assert!(!spawn_failed);
    assert_eq!(progress_snapshots, vec![expected_export]);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_append_call(&calls[0], "page-id-1", "- 22:14 Point B");
}

#[test]
fn p_n8_flush_notion_append_json_failure() {
    let runner = PinRunner::new(vec![exit_output(
        Some(1),
        r#"{"ok":false,"error":{"code":"RATE_LIMIT","message":"rate limited"}}"#,
        "",
    )]);
    let mut record = sample_append_record(notion_target_export(), "page-id-1");
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(outcome, ExportOutcome::Failed("rate limited".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: Some("page-id-1".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("rate limited".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_append_call(&calls[0], "page-id-1", "- 22:14 Point B");
}

#[test]
fn p_n9_flush_notion_append_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(std::io::ErrorKind::NotFound, "gone")]);
    let mut record = sample_append_record(notion_target_export(), "page-id-1");
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(outcome, ExportOutcome::Failed("gone".to_string()));
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: Some("page-id-1".to_string()),
            exported_blocks: 0,
            exported_items_in_block: 1,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("gone".to_string()),
        }
    );
    assert!(spawn_failed);
    assert_eq!(progress_count, 0);
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_notion_append_call(&calls[0], "page-id-1", "- 22:14 Point B");
}

#[test]
fn p_n10_flush_notion_deadline_already_elapsed_skips_runner() {
    let runner = PinRunner::new(vec![]);
    let mut record = sample_keynote_record(notion_target_export());
    record.export.last_error = Some("kept".to_string());
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut progress_count = 0usize;
    let mut ctx = ExportRunCtx {
        bin: &bin,
        utc_offset: utc(),
        runner: &runner,
        deadline: past_deadline(),
        spawn_failed: &mut spawn_failed,
    };

    let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
        progress_count += 1;
    });

    assert_eq!(outcome, ExportOutcome::DeadlineReached);
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("kept".to_string()),
        }
    );
    assert!(!spawn_failed);
    assert_eq!(progress_count, 0);
    assert_eq!(runner.raw_args(), Vec::<Vec<String>>::new());
}

#[test]
fn p_n11_flush_notion_temp_file_lifecycle_on_success_and_failure() {
    let bin = PathBuf::from("notion");

    // 1) create ok + 2) append ok (multi-block)
    {
        let runner = PinRunner::new(vec![
            ok_json(r#"{"ok":true,"id":"page-life-1"}"#),
            ok_json(r#"{"ok":true}"#),
        ]);
        let mut record = sample_keynote_record(notion_target_export());
        record.blocks.push(NoteBlock::Summary {
            at: Timestamp::from_millis(1_700_000_120_000),
            markdown: "Summary text".to_string(),
        });
        let mut spawn_failed = false;
        let mut progress_count = 0usize;
        let mut ctx = ExportRunCtx {
            bin: &bin,
            utc_offset: utc(),
            runner: &runner,
            deadline: None,
            spawn_failed: &mut spawn_failed,
        };
        let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
            progress_count += 1;
        });
        assert_eq!(outcome, ExportOutcome::UpToDate);
        assert_eq!(
            record.export,
            NoteExportRecord {
                target: notion_target_export(),
                remote_handle: Some("page-life-1".to_string()),
                exported_blocks: 2,
                exported_items_in_block: 0,
                exported_summary_chars: 0,
                failure_notified: false,
                last_error: None,
            }
        );
        assert!(!spawn_failed);
        assert_eq!(progress_count, 2);
        let calls = runner.calls();
        assert_eq!(calls.len(), 2);
        assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
        assert_notion_append_call(
            &calls[1],
            "page-life-1",
            "\n## Summary · 22:15\nSummary text",
        );
    }

    // 3) create failure (JSON) and 4) append failure (Spawn)
    {
        let runner = PinRunner::new(vec![exit_output(
            Some(1),
            r#"{"ok":false,"error":"bad create"}"#,
            "",
        )]);
        let mut record = sample_keynote_record(notion_target_export());
        let mut spawn_failed = false;
        let mut progress_count = 0usize;
        let mut ctx = ExportRunCtx {
            bin: &bin,
            utc_offset: utc(),
            runner: &runner,
            deadline: None,
            spawn_failed: &mut spawn_failed,
        };
        let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
            progress_count += 1;
        });
        assert_eq!(outcome, ExportOutcome::Failed("bad create".to_string()));
        assert_eq!(record.export.last_error, Some("bad create".to_string()));
        assert!(!spawn_failed);
        assert_eq!(progress_count, 0);
        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        assert_notion_create_call(&calls[0], "## Key points\n- 22:13 Point A");
    }

    {
        let runner = PinRunner::new(vec![spawn_err(std::io::ErrorKind::NotFound, "no cli")]);
        let mut record = sample_append_record(notion_target_export(), "page-life-1");
        let mut spawn_failed = false;
        let mut progress_count = 0usize;
        let mut ctx = ExportRunCtx {
            bin: &bin,
            utc_offset: utc(),
            runner: &runner,
            deadline: None,
            spawn_failed: &mut spawn_failed,
        };
        let outcome = flush_notion(&mut record, "parent-1", &mut ctx, &mut |_| {
            progress_count += 1;
        });
        assert_eq!(outcome, ExportOutcome::Failed("no cli".to_string()));
        assert_eq!(record.export.last_error, Some("no cli".to_string()));
        assert!(spawn_failed);
        assert_eq!(progress_count, 0);
        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        assert_notion_append_call(&calls[0], "page-life-1", "- 22:14 Point B");
    }
}

// ---------------------------------------------------------------------------
// P-R1 .. P-R7: remote item mutation helpers
// ---------------------------------------------------------------------------

#[test]
fn p_r1a_mutate_obsidian_item_remove_ok() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_obsidian_item("VaultA", "RTT/note.md", &kind, &mut ctx);

    assert_eq!(res, Ok(()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "replace",
            "--vault",
            "VaultA",
            "--json",
            "--find",
            "- 22:13 Point A",
            "--replace",
            "",
            "--",
            "RTT/note.md",
        ])]
    );
}

#[test]
fn p_r1b_mutate_obsidian_item_edit_ok() {
    let runner = PinRunner::new(vec![ok_json(r#"{"ok":true}"#)]);
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Edit {
        old_line: "- 22:13 Point A".to_string(),
        new_line: "- 22:13 Point A revised".to_string(),
        old_content: "22:13 Point A".to_string(),
        new_content: "22:13 Point A revised".to_string(),
    };

    let res = mutate_obsidian_item("VaultA", "RTT/note.md", &kind, &mut ctx);

    assert_eq!(res, Ok(()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "replace",
            "--vault",
            "VaultA",
            "--json",
            "--find",
            "- 22:13 Point A",
            "--replace",
            "- 22:13 Point A revised",
            "--",
            "RTT/note.md",
        ])]
    );
}

#[test]
fn p_r2_mutate_obsidian_item_json_failure() {
    let runner = PinRunner::new(vec![exit_output(
        Some(1),
        r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"target line not found"}}"#,
        "",
    )]);
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_obsidian_item("VaultA", "RTT/note.md", &kind, &mut ctx);

    assert_eq!(res, Err("target line not found".to_string()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "replace",
            "--vault",
            "VaultA",
            "--json",
            "--find",
            "- 22:13 Point A",
            "--replace",
            "",
            "--",
            "RTT/note.md",
        ])]
    );
}

#[test]
fn p_r3_mutate_obsidian_item_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(
        std::io::ErrorKind::NotFound,
        "obsidian missing",
    )]);
    let bin = PathBuf::from("bitefoundry-obsidian");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_obsidian_item("VaultA", "RTT/note.md", &kind, &mut ctx);

    assert_eq!(res, Err("obsidian missing".to_string()));
    assert!(spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "notes",
            "replace",
            "--vault",
            "VaultA",
            "--json",
            "--find",
            "- 22:13 Point A",
            "--replace",
            "",
            "--",
            "RTT/note.md",
        ])]
    );
}

#[test]
fn p_r4a_mutate_notion_item_list_then_edit_ok() {
    let runner = PinRunner::new(vec![
        ok_json(
            r#"{"ok":true,"blocks":[{"id":"blk-1","type":"bulleted_list_item","text":"22:13 Point A"}]}"#,
        ),
        ok_json(r#"{"ok":true}"#),
    ]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Edit {
        old_line: "- 22:13 Point A".to_string(),
        new_line: "- 22:13 Point A revised".to_string(),
        old_content: "22:13 Point A".to_string(),
        new_content: "22:13 Point A revised".to_string(),
    };

    let res = mutate_notion_item("page-1", &kind, &mut ctx);

    assert_eq!(res, Ok(()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&["blocks", "list", "--json", "--limit", "100", "--", "page-1"]),
            s(&[
                "blocks",
                "edit",
                "--json",
                "--text",
                "22:13 Point A revised",
                "--",
                "blk-1",
            ]),
        ]
    );
}

#[test]
fn p_r4b_mutate_notion_item_list_then_delete_ok() {
    let runner = PinRunner::new(vec![
        ok_json(
            r#"{"ok":true,"blocks":[{"id":"blk-1","type":"bulleted_list_item","text":"22:13 Point A"}]}"#,
        ),
        ok_json(r#"{"ok":true}"#),
    ]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_notion_item("page-1", &kind, &mut ctx);

    assert_eq!(res, Ok(()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&["blocks", "list", "--json", "--limit", "100", "--", "page-1"]),
            s(&["blocks", "delete", "--json", "--", "blk-1"]),
        ]
    );
}

#[test]
fn p_r5a_find_unique_notion_list_block_spawn_error() {
    let runner = PinRunner::new(vec![spawn_err(
        std::io::ErrorKind::NotFound,
        "notion missing",
    )]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let res = find_unique_notion_list_block("page-1", "- 22:13 Point A", "22:13 Point A", &mut ctx);

    assert_eq!(res, Err("notion missing".to_string()));
    assert!(spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "blocks", "list", "--json", "--limit", "100", "--", "page-1",
        ])]
    );
}

#[test]
fn p_r5b_find_unique_notion_list_block_json_failure() {
    let runner = PinRunner::new(vec![exit_output(
        Some(1),
        r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"page not found"}}"#,
        "",
    )]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };

    let res = find_unique_notion_list_block("page-1", "- 22:13 Point A", "22:13 Point A", &mut ctx);

    assert_eq!(res, Err("page not found".to_string()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![s(&[
            "blocks", "list", "--json", "--limit", "100", "--", "page-1",
        ])]
    );
}

#[test]
fn p_r6_mutate_notion_item_edit_json_failure() {
    let runner = PinRunner::new(vec![
        ok_json(
            r#"{"ok":true,"blocks":[{"id":"blk-1","type":"bulleted_list_item","text":"22:13 Point A"}]}"#,
        ),
        exit_output(
            Some(0),
            r#"{"ok":false,"error":{"code":"CONFLICT","message":"block locked"}}"#,
            "",
        ),
    ]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Edit {
        old_line: "- 22:13 Point A".to_string(),
        new_line: "- 22:13 Point A revised".to_string(),
        old_content: "22:13 Point A".to_string(),
        new_content: "22:13 Point A revised".to_string(),
    };

    let res = mutate_notion_item("page-1", &kind, &mut ctx);

    assert_eq!(res, Err("block locked".to_string()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&["blocks", "list", "--json", "--limit", "100", "--", "page-1"]),
            s(&[
                "blocks",
                "edit",
                "--json",
                "--text",
                "22:13 Point A revised",
                "--",
                "blk-1",
            ]),
        ]
    );
}

#[test]
fn p_r7a_mutate_notion_item_delete_timeout_error() {
    let runner = PinRunner::new(vec![
        ok_json(
            r#"{"ok":true,"blocks":[{"id":"blk-1","type":"bulleted_list_item","text":"22:13 Point A"}]}"#,
        ),
        timeout_err(),
    ]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_notion_item("page-1", &kind, &mut ctx);

    assert_eq!(res, Err("timed out".to_string()));
    assert!(!spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&["blocks", "list", "--json", "--limit", "100", "--", "page-1"]),
            s(&["blocks", "delete", "--json", "--", "blk-1"]),
        ]
    );
}

#[test]
fn p_r7b_mutate_notion_item_delete_spawn_error() {
    let runner = PinRunner::new(vec![
        ok_json(
            r#"{"ok":true,"blocks":[{"id":"blk-1","type":"bulleted_list_item","text":"22:13 Point A"}]}"#,
        ),
        spawn_err(std::io::ErrorKind::NotFound, "notion vanished"),
    ]);
    let bin = PathBuf::from("notion");
    let mut spawn_failed = false;
    let mut ctx = RemoteExecCtx {
        bin: &bin,
        runner: &runner,
        deadline: None,
        spawn_failed: &mut spawn_failed,
    };
    let kind = RemoteMutationKind::Remove {
        old_line: "- 22:13 Point A".to_string(),
        old_content: "22:13 Point A".to_string(),
    };

    let res = mutate_notion_item("page-1", &kind, &mut ctx);

    assert_eq!(res, Err("notion vanished".to_string()));
    assert!(spawn_failed);
    assert_eq!(
        runner.raw_args(),
        vec![
            s(&["blocks", "list", "--json", "--limit", "100", "--", "page-1"]),
            s(&["blocks", "delete", "--json", "--", "blk-1"]),
        ]
    );
}

// ---------------------------------------------------------------------------
// P-F1 .. P-F2: flush_pending_export_with_cache CLI-not-found failure sites
// ---------------------------------------------------------------------------

#[test]
fn p_f1_flush_pending_export_obsidian_cli_not_found() {
    let runner = PinRunner::new(vec![]);
    let mut record = sample_keynote_record(obsidian_target_export("RTT"));
    let empty_path = OsString::new();
    let mut progress_count = 0usize;

    let outcome = flush_pending_export_with_cache(
        &mut record,
        utc(),
        &runner,
        &empty_path,
        None,
        None,
        |_| progress_count += 1,
    );

    assert_eq!(
        outcome,
        ExportOutcome::Failed("Obsidian CLI not found".to_string())
    );
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: obsidian_target_export("RTT"),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("Obsidian CLI not found".to_string()),
        }
    );
    assert_eq!(progress_count, 0);
    assert_eq!(runner.raw_args(), Vec::<Vec<String>>::new());
}

#[test]
fn p_f2_flush_pending_export_notion_cli_not_found() {
    let runner = PinRunner::new(vec![]);
    let mut record = sample_keynote_record(notion_target_export());
    let empty_path = OsString::new();
    let mut progress_count = 0usize;

    let outcome = flush_pending_export_with_cache(
        &mut record,
        utc(),
        &runner,
        &empty_path,
        None,
        None,
        |_| progress_count += 1,
    );

    assert_eq!(
        outcome,
        ExportOutcome::Failed("Notion CLI not found".to_string())
    );
    assert_eq!(
        record.export,
        NoteExportRecord {
            target: notion_target_export(),
            remote_handle: None,
            exported_blocks: 0,
            exported_items_in_block: 0,
            exported_summary_chars: 0,
            failure_notified: false,
            last_error: Some("Notion CLI not found".to_string()),
        }
    );
    assert_eq!(progress_count, 0);
    assert_eq!(runner.raw_args(), Vec::<Vec<String>>::new());
}

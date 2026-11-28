//! Tests for meeting brief rendering, Obsidian/Notion review lifecycles, atomic `reviews.json`
//! storage/locking, `--merge-reviews` output/exit behavior, R-S4 path validation, and NI-R1
//! (`review-plan` sections 3.1-3.3, 4.2, 5.3, 5.5, 8: RT-3..RT-6, NI-R1).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rtt_core::{
    ActionItem, BriefOutput, NoteEvent, NoteId, NoteSink, NotesExport, NotesSettings,
    ReviewDatabase, ReviewDbLister, ReviewState, ReviewStatus, ReviewTrigger, SharedNotesSettings,
    Timestamp, UiSink, UiUpdate,
};
use rtt_notes::{
    find_cli, format_notion_db_list_problem, list_review_databases, note_brief_md_path,
    render_brief_markdown, render_notion_brief_markdown, run_merge_reviews,
    scan_recent_note_json_files, validate_obsidian_rel_path, CliError, CliKind, CliOutput,
    CliRunner, NotesService, Proposal, ProposalBackend, ProposalStatus, ReviewQueue, ReviewStore,
    SystemCliRunner, UtcOffset, PROBLEM_NOTION_NOT_FOUND, REVIEWS_FILE_NAME, STALE_LOCK_AGE,
    STARTUP_RETRY_MAX_AGE,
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
            "rtt-review-test-{label}-{}-{seq}",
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

#[derive(Debug, Clone)]
struct RecordedCall {
    args: Vec<String>,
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
        _timeout: Duration,
    ) -> Result<CliOutput, CliError> {
        let file_content = args
            .iter()
            .position(|a| a == "--file")
            .and_then(|idx| args.get(idx + 1))
            .and_then(|p| fs::read_to_string(p).ok());

        self.calls.lock().unwrap().push(RecordedCall {
            args: args.to_vec(),
        });

        (self.responder)(program, args, file_content.as_deref())
    }
}

#[derive(Default)]
struct RecordingUi {
    updates: Mutex<Vec<UiUpdate>>,
}

impl RecordingUi {
    fn updates(&self) -> Vec<UiUpdate> {
        self.updates.lock().unwrap().clone()
    }

    fn notices(&self) -> Vec<String> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::Notice(msg) => Some(msg),
                _ => None,
            })
            .collect()
    }

    fn review_states(&self) -> Vec<(NoteId, ReviewState)> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::NotesReview { id, state } => Some((id, state)),
                _ => None,
            })
            .collect()
    }

    fn review_statuses(&self) -> Vec<ReviewStatus> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::ReviewStatus(s) => Some(s),
                _ => None,
            })
            .collect()
    }
}

impl UiSink for RecordingUi {
    fn send(&self, update: UiUpdate) {
        self.updates.lock().unwrap().push(update);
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

fn fixed_ts() -> Timestamp {
    // 2026-11-27T09:30:00Z
    Timestamp::from_millis((1_795_737_600 + 9 * 3600 + 30 * 60) * 1000)
}

fn sample_brief() -> BriefOutput {
    BriefOutput {
        decisions: vec![
            "Adopt atomic reviews.json updates".to_string(),
            "Keep rejected Notion rows untouched".to_string(),
        ],
        actions: vec![
            ActionItem {
                task: "Publish release checklist".to_string(),
                owner: Some("Alex".to_string()),
                due: Some("2026-12-01".to_string()),
            },
            ActionItem {
                task: "Verify vault permissions".to_string(),
                owner: Some("Sam".to_string()),
                due: None,
            },
            ActionItem {
                task: "Run regression pass".to_string(),
                owner: None,
                due: Some("Friday".to_string()),
            },
            ActionItem {
                task: "Archive staging notes".to_string(),
                owner: None,
                due: None,
            },
        ],
        questions: vec!["Should poll interval default stay 300s?".to_string()],
    }
}

// ============================================================================
// RT-3: render_brief_markdown fixed output (R-5, RV-11)
// ============================================================================

#[test]
fn rt3_render_brief_markdown_fixed_obsidian_and_empty_sections() {
    let id = NoteId("20261127-093000".to_string());
    let md = render_brief_markdown(
        "Weekly Sync 2026-11-27",
        &id,
        fixed_ts(),
        &sample_brief(),
        "RTT/Decisions",
        Some("Weekly Sync 2026-11-27"),
    );

    let expected = "\
---
rtt-status: pending
rtt-note: 20261127-093000
rtt-created: 2026-11-27T09:30:00Z
---

# Weekly Sync 2026-11-27 — Brief

> Review and edit this document. Set `rtt-status` to `approved` to merge it into RTT/Decisions, or `rejected` to discard it.

## Decisions
- Adopt atomic reviews.json updates
- Keep rejected Notion rows untouched

## Action items
- [ ] Publish release checklist — Alex — due 2026-12-01
- [ ] Verify vault permissions — Sam
- [ ] Run regression pass — due Friday
- [ ] Archive staging notes

## Open questions
- Should poll interval default stay 300s?

Source: [[Weekly Sync 2026-11-27]]
";
    assert_eq!(md, expected);

    // Empty sections render `- None`, and `source_link = None` omits the Source line.
    let sparse_brief = BriefOutput {
        decisions: vec!["Freeze schema at v7".to_string()],
        actions: Vec::new(),
        questions: Vec::new(),
    };
    let sparse_md = render_brief_markdown(
        "Design Review",
        &id,
        fixed_ts(),
        &sparse_brief,
        "Product Hub",
        None,
    );
    let expected_sparse = "\
---
rtt-status: pending
rtt-note: 20261127-093000
rtt-created: 2026-11-27T09:30:00Z
---

# Design Review — Brief

> Review and edit this document. Set `rtt-status` to `approved` to merge it into Product Hub, or `rejected` to discard it.

## Decisions
- Freeze schema at v7

## Action items
- None

## Open questions
- None
";
    assert_eq!(sparse_md, expected_sparse);
    assert!(!sparse_md.contains("Source: [["));

    // Notion body omits YAML frontmatter and Source wikilink, using Notion Status wording (R-7, RV-11).
    let notion_body = render_notion_brief_markdown("Design Review", &sparse_brief, "Product Hub");
    assert!(!notion_body.starts_with("---"));
    assert!(notion_body.starts_with("# Design Review — Brief\n\n"));
    assert!(notion_body.contains(
        "> Review and edit this document. Set `Status` to `Approved` to merge it into Product Hub, or `Rejected` to discard it."
    ));
    assert!(notion_body.contains("## Action items\n- None\n"));
    assert!(notion_body.contains("## Open questions\n- None\n"));
    assert!(!notion_body.contains("Source: [["));
}

// ============================================================================
// RT-4: Obsidian propose -> pending -> approved (move+merged), rejected, gone,
//       collision (2), R-9 re-propose, and NotesService integration
// ============================================================================

#[test]
fn rt4_obsidian_propose_pending_approved_collision_and_replace_fallback() {
    let data = TempDir::new("rt4-obs-approve");
    let fake_path = TempDir::new("rt4-obs-approve-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    // State toggled by the test between sync passes.
    let remote_status = Arc::new(Mutex::new("pending".to_string()));
    let remote_status_c = Arc::clone(&remote_status);
    let create_attempt = Arc::new(Mutex::new(0usize));
    let create_attempt_c = Arc::clone(&create_attempt);
    let move_attempt = Arc::new(Mutex::new(0usize));
    let move_attempt_c = Arc::clone(&move_attempt);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let mut n = create_attempt_c.lock().unwrap();
            *n += 1;
            if *n == 1 {
                return err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"ALREADY_EXISTS","message":"Note already exists"}}"#,
                );
            }
            let title = args.last().unwrap();
            return ok_out(&format!(
                r#"{{"created":true,"rel_path":"RTT/Review/{title}.md"}}"#
            ));
        }
        if args.starts_with(&["notes".to_string(), "read".to_string()]) {
            let status = remote_status_c.lock().unwrap().clone();
            return ok_out(&format!(
                r#"{{"summary":{{"frontmatter":{{"rtt-status":"{status}"}}}}}}"#
            ));
        }
        if args.starts_with(&["notes".to_string(), "move".to_string()]) {
            let mut n = move_attempt_c.lock().unwrap();
            *n += 1;
            if *n == 1 {
                return err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"CONFLICT","message":"File already exists"}}"#,
                );
            }
            let dst = args.last().unwrap();
            return ok_out(&format!(r#"{{"moved":true,"dst":"{dst}"}}"#));
        }
        if args.starts_with(&["notes".to_string(), "replace".to_string()]) {
            // Simulate `notes replace` only searching the body and failing on YAML frontmatter (R-11).
            return err_out(
                1,
                r#"{"ok":false,"error":{"code":"NO_MATCH","message":"Literal not found in Markdown body"}}"#,
            );
        }
        panic!("unexpected CLI call: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "vault-main".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });
    let queue = ReviewQueue::with_runner(
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        ReviewStore::new(data.path().to_path_buf()),
        settings,
        Some(OsString::from(fake_path.path())),
    );

    let id = NoteId("20261127-093000".to_string());
    let state = queue.propose(&id, "RTT 2026-11-27 09:30", fixed_ts(), &sample_brief());
    assert_eq!(
        state,
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    assert_eq!(queue.pending_count(), 1);
    assert!(note_brief_md_path(data.path(), &id).is_file());

    // First create collided -> second create succeeded with ` (2)` and `--content=---...`.
    let calls_after_propose = runner.calls();
    let create_calls: Vec<&RecordedCall> = calls_after_propose
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "create".to_string()])
        })
        .collect();
    assert_eq!(create_calls.len(), 2);
    assert_eq!(
        create_calls[0].args.last().unwrap(),
        "RTT 2026-11-27 0930 — Brief"
    );
    assert_eq!(
        create_calls[1].args.last().unwrap(),
        "RTT 2026-11-27 0930 — Brief (2)"
    );
    assert!(create_calls[1]
        .args
        .iter()
        .any(|a| a.starts_with("--content=---\nrtt-status: pending")));

    // Sync #1 while pending: no changes, still pending.
    let changes_pending = queue.sync();
    assert!(changes_pending.is_empty());
    assert_eq!(queue.pending_count(), 1);

    // Reviewer approves with mixed case and whitespace (R-6).
    *remote_status.lock().unwrap() = "  Approved  ".to_string();
    let outcome = queue.sync_detailed();
    assert_eq!(outcome.failed, 0);
    assert_eq!(outcome.pending, 0);
    assert_eq!(
        outcome.changes,
        vec![(
            id.clone(),
            ReviewState::Merged {
                target: "RTT/Decisions".to_string(),
            }
        )]
    );
    assert_eq!(
        outcome.lines,
        vec!["merged RTT 2026-11-27 09:30 (2) -> RTT/Decisions".to_string()]
    );

    // Move retried with ` (2)` on collision; replace was attempted best-effort and did not fail merge.
    let all_calls = runner.calls();
    let move_calls: Vec<&RecordedCall> = all_calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "move".to_string()])
        })
        .collect();
    assert_eq!(move_calls.len(), 2);
    assert_eq!(
        move_calls[0].args.last().unwrap(),
        "RTT/Decisions/RTT 2026-11-27 0930 — Brief (2).md"
    );
    assert_eq!(
        move_calls[1].args.last().unwrap(),
        "RTT/Decisions/RTT 2026-11-27 0930 — Brief (2) (2).md"
    );

    let replace_calls: Vec<&RecordedCall> = all_calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "replace".to_string()])
        })
        .collect();
    assert_eq!(replace_calls.len(), 1);
    assert!(replace_calls[0]
        .args
        .contains(&"rtt-status: Approved".to_string()));
    assert!(replace_calls[0]
        .args
        .contains(&"rtt-status: merged".to_string()));

    let saved = queue.store().load().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].status, ProposalStatus::Merged);
}

#[test]
fn rt4_obsidian_repropose_r9_rejected_and_gone() {
    let data = TempDir::new("rt4-obs-r9");
    let fake_path = TempDir::new("rt4-obs-r9-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let runner = FakeCliRunner::new(|_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let title = args.last().unwrap();
            return ok_out(&format!(
                r#"{{"created":true,"rel_path":"RTT/Review/{title}.md"}}"#
            ));
        }
        if args.starts_with(&["notes".to_string(), "read".to_string()]) {
            let path = args.last().unwrap();
            if path.contains("(2)") {
                // Second proposal was removed manually -> Gone (R-14).
                return err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"Note not found"}}"#,
                );
            }
            // First proposal was rejected by reviewer (R-13).
            return ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"Rejected"}}}"#);
        }
        if args.starts_with(&["notes".to_string(), "delete".to_string()]) {
            assert!(args.contains(&"--yes".to_string()));
            return ok_out(r#"{"deleted":true}"#);
        }
        panic!("unexpected CLI call: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Work".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });
    let queue = ReviewQueue::with_runner(
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        ReviewStore::new(data.path().to_path_buf()),
        settings,
        Some(OsString::from(fake_path.path())),
    );

    let id = NoteId("20261127-101500".to_string());
    assert_eq!(
        queue.propose(&id, "Sprint Review", fixed_ts(), &sample_brief()),
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    // R-9: Second proposal for the same note while first is still Pending must NOT overwrite
    // the first file; it jumps straight to ` (2)` and keeps both Pending.
    assert_eq!(
        queue.propose(&id, "Sprint Review", fixed_ts(), &sample_brief()),
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    assert_eq!(queue.pending_count(), 2);

    let create_titles: Vec<String> = runner
        .calls()
        .into_iter()
        .filter(|c| {
            c.args
                .starts_with(&["notes".to_string(), "create".to_string()])
        })
        .map(|c| c.args.last().unwrap().clone())
        .collect();
    assert_eq!(
        create_titles,
        vec![
            "Sprint Review — Brief".to_string(),
            "Sprint Review — Brief (2)".to_string(),
        ]
    );

    let outcome = queue.sync_detailed();
    assert_eq!(outcome.failed, 0);
    assert_eq!(outcome.pending, 0);
    assert_eq!(outcome.changes, vec![(id.clone(), ReviewState::Rejected)]);
    assert_eq!(outcome.lines, vec!["rejected Sprint Review".to_string()]);

    let saved = queue.store().load().unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].status, ProposalStatus::Rejected);
    assert_eq!(saved[1].status, ProposalStatus::Gone);

    // Subsequent sync performs zero CLI calls because neither proposal is pending.
    let before = runner.calls().len();
    let second = queue.sync_detailed();
    assert_eq!(runner.calls().len(), before);
    assert_eq!(second.pending, 0);
    assert!(second.changes.is_empty());
}

#[test]
fn rt4_notes_service_handles_brief_event_check_now_and_consecutive_failure_notice() {
    let data = TempDir::new("rt4-svc");
    let fake_path = TempDir::new("rt4-svc-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let fail_reads = Arc::new(Mutex::new(true));
    let fail_reads_c = Arc::clone(&fail_reads);

    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "create".to_string()]) {
            let title = args.last().unwrap();
            return ok_out(&format!(
                r#"{{"created":true,"rel_path":"RTT/Review/{title}.md"}}"#
            ));
        }
        if args.starts_with(&["notes".to_string(), "read".to_string()]) {
            if *fail_reads_c.lock().unwrap() {
                return Err(CliError::Timeout {
                    timeout: Duration::from_secs(30),
                });
            }
            return ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"approved"}}}"#);
        }
        if args.starts_with(&["notes".to_string(), "move".to_string()]) {
            let dst = args.last().unwrap();
            return ok_out(&format!(r#"{{"moved":true,"dst":"{dst}"}}"#));
        }
        if args.starts_with(&["notes".to_string(), "replace".to_string()]) {
            return ok_out(r#"{"replaced":true}"#);
        }
        panic!("unexpected CLI call: {args:?}");
    });

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Team".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });
    let ui = Arc::new(RecordingUi::default());
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings,
        Arc::clone(&ui) as Arc<dyn UiSink>,
        UtcOffset::UTC,
        runner,
        Some(OsString::from(fake_path.path())),
    );

    let id = NoteId("20261127-140000".to_string());
    svc.send(NoteEvent::Started {
        id: id.clone(),
        title: "Architecture Sync".to_string(),
        started_at: fixed_ts(),
    });
    svc.send(NoteEvent::Brief {
        id: id.clone(),
        at: fixed_ts(),
        brief: sample_brief(),
    });
    assert!(svc.wait_idle(TEST_HANG_GUARD));

    // First sync failure: NotesReview gets Failed, no Notice banner yet.
    svc.check_now();
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert!(ui.notices().is_empty());

    // Second consecutive sync failure: short sanitized RV-6 Notice emitted once (R-15).
    svc.check_now();
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert_eq!(ui.notices(), vec!["Brief failed: timed out".to_string()]);

    // Third consecutive failure must not spam duplicate notices.
    svc.check_now();
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    assert_eq!(ui.notices().len(), 1);

    // Recovery: reviewer approves -> merges cleanly and pending count drops to 0.
    *fail_reads.lock().unwrap() = false;
    svc.check_now();
    assert!(svc.wait_idle(TEST_HANG_GUARD));
    svc.shutdown(TEST_HANG_GUARD);

    let states = ui.review_states();
    assert_eq!(
        states.first(),
        Some(&(
            id.clone(),
            ReviewState::Proposed {
                target: "Obsidian · RTT/Review".to_string(),
            }
        ))
    );
    assert_eq!(
        states.last(),
        Some(&(
            id,
            ReviewState::Merged {
                target: "RTT/Decisions".to_string(),
            }
        ))
    );
    assert_eq!(
        ui.review_statuses().last(),
        Some(&ReviewStatus { pending: 0 })
    );
}

// ============================================================================
// RT-5: Notion propose -> Approved -> export/create/update, mid-merge resume
//       (single final page), Rejected, Gone, and ReviewDbLister validation
// ============================================================================

#[test]
fn rt5_notion_propose_approved_crash_recovery_rejected_and_db_lister() {
    let data = TempDir::new("rt5-notion");
    let fake_path = TempDir::new("rt5-notion-path");
    let _not = create_fake_npm_cli_dir(fake_path.path(), CliKind::Notion);

    let row_status = Arc::new(Mutex::new("Pending".to_string()));
    let row_status_c = Arc::clone(&row_status);
    let fail_first_update = Arc::new(Mutex::new(true));
    let fail_first_update_c = Arc::clone(&fail_first_update);
    let exported_temp_paths = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let exported_temp_paths_c = Arc::clone(&exported_temp_paths);

    let runner = FakeCliRunner::new(move |_prog, args, file_content| {
        if args == ["--version"] {
            return ok_out("notion 0.4.8\n");
        }
        if args.starts_with(&["db".to_string(), "list".to_string()]) {
            return ok_out(
                r#"{
                    "ok": true,
                    "databases": [
                        {"id": "db-valid", "title": "Brief Reviews", "archived": false},
                        {"id": "db-invalid", "title": "Missing States", "archived": false},
                        {"id": "db-archived", "title": "Old Archive", "archived": true}
                    ]
                }"#,
            );
        }
        if args.starts_with(&["db".to_string(), "get".to_string()]) {
            let db_id = args.last().unwrap().as_str();
            if db_id == "db-valid" {
                return ok_out(
                    r#"{
                        "id": "db-valid",
                        "properties": {
                            "Status": {
                                "type": "status",
                                "status": {
                                    "options": [
                                        {"name": "Pending"},
                                        {"name": "Approved"},
                                        {"name": "Rejected"},
                                        {"name": "Merged"}
                                    ]
                                }
                            }
                        }
                    }"#,
                );
            }
            return ok_out(
                r#"{
                    "id": "db-invalid",
                    "properties": {
                        "Status": {
                            "type": "select",
                            "select": {
                                "options": [
                                    {"name": "Pending"},
                                    {"name": "Approved"}
                                ]
                            }
                        }
                    }
                }"#,
            );
        }
        if args.starts_with(&["db".to_string(), "create-item".to_string()]) {
            let title_idx = args.iter().position(|a| a == "--title").unwrap() + 1;
            let status_idx = args.iter().position(|a| a == "--status").unwrap() + 1;
            let body_idx = args.iter().position(|a| a == "--body").unwrap() + 1;
            assert_eq!(args[status_idx], "Pending");
            assert!(
                !args[body_idx].starts_with("---"),
                "Notion body must omit YAML frontmatter"
            );
            assert!(args[body_idx].contains("Set `Status` to `Approved`"));
            if args[title_idx].contains("(2)") {
                return ok_out(r#"{"ok":true,"id":"row-2"}"#);
            }
            return ok_out(r#"{"ok":true,"id":"row-1"}"#);
        }
        if args.starts_with(&["pages".to_string(), "get".to_string()]) {
            let row = args.last().unwrap().as_str();
            if row == "row-2" {
                return ok_out(
                    r#"{"id":"row-2","properties":{"Status":{"select":{"name":"Rejected"}}}}"#,
                );
            }
            let st = row_status_c.lock().unwrap().clone();
            return ok_out(&format!(
                r#"{{"id":"row-1","properties":{{"Status":{{"status":{{"name":"{st}"}}}}}}}}"#
            ));
        }
        if args.starts_with(&["pages".to_string(), "export".to_string()]) {
            let out_idx = args.iter().position(|a| a == "--out").unwrap() + 1;
            let out_path = PathBuf::from(&args[out_idx]);
            fs::write(
                &out_path,
                "# Product Review — Brief\n\n## Decisions\n- Human-edited decision\n",
            )
            .unwrap();
            exported_temp_paths_c.lock().unwrap().push(out_path);
            return ok_out(r#"{"ok":true}"#);
        }
        if args.starts_with(&["pages".to_string(), "create".to_string()]) {
            assert!(args.contains(&"--parent".to_string()));
            assert!(args.contains(&"parent-hub".to_string()));
            let body = file_content.expect("temp file content must be readable");
            assert!(body.contains("Human-edited decision"));
            return ok_out(r#"{"ok":true,"id":"final-page-42"}"#);
        }
        if args.starts_with(&["db".to_string(), "update-item".to_string()]) {
            assert!(args.contains(&"--status".to_string()));
            assert!(args.contains(&"Merged".to_string()));
            let mut should_fail = fail_first_update_c.lock().unwrap();
            if *should_fail {
                *should_fail = false;
                return err_out(
                    1,
                    r#"{"ok":false,"error":{"code":"RATE_LIMIT","message":"Rate limited; retry later"}}"#,
                );
            }
            return ok_out(r#"{"ok":true}"#);
        }
        panic!("unexpected Notion CLI call: {args:?}");
    });

    // 1. Verify ReviewDbLister via list_review_databases and NotesService.
    let (dbs, problems) = list_review_databases(runner.as_ref(), fake_path.path().as_os_str());
    assert!(problems.is_empty());
    assert_eq!(
        dbs,
        vec![
            ReviewDatabase {
                id: "db-valid".to_string(),
                title: "Brief Reviews".to_string(),
                valid: true,
            },
            ReviewDatabase {
                id: "db-invalid".to_string(),
                title: "Missing States".to_string(),
                valid: false,
            },
        ]
    );

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Notion {
            parent: "parent-hub".to_string(),
            parent_title: "Product Hub".to_string(),
            review_db: Some("db-valid".to_string()),
            review_db_title: Some("Brief Reviews".to_string()),
        },
        review: true,
    });
    let svc = NotesService::start_with_runner(
        data.path().to_path_buf(),
        settings.clone(),
        Arc::new(RecordingUi::default()),
        UtcOffset::UTC,
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        Some(OsString::from(fake_path.path())),
    );
    let (svc_dbs, svc_problems) = ReviewDbLister::list(svc.as_ref());
    svc.shutdown(TEST_HANG_GUARD);
    assert!(svc_problems.is_empty());
    assert_eq!(svc_dbs, dbs);

    // 2. Propose two briefs (first becomes row-1, second re-propose becomes row-2 per R-9).
    let queue = ReviewQueue::with_runner(
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        ReviewStore::new(data.path().to_path_buf()),
        settings,
        Some(OsString::from(fake_path.path())),
    );

    let id1 = NoteId("20261127-110000".to_string());
    let id2 = NoteId("20261127-110500".to_string());
    assert_eq!(
        queue.propose(&id1, "Product Review", fixed_ts(), &sample_brief()),
        ReviewState::Proposed {
            target: "Notion · Brief Reviews".to_string(),
        }
    );
    assert_eq!(
        queue.propose(&id2, "Product Review", fixed_ts(), &sample_brief()),
        ReviewState::Proposed {
            target: "Notion · Brief Reviews".to_string(),
        }
    );
    assert_eq!(queue.pending_count(), 2);

    // 3. Sync #1: row-1 is Pending; row-2 is Rejected (R-13: untouched in Notion, no delete/archive).
    let pass1 = queue.sync_detailed();
    assert_eq!(pass1.failed, 0);
    assert_eq!(pass1.pending, 1);
    assert_eq!(pass1.changes, vec![(id2.clone(), ReviewState::Rejected)]);
    assert_eq!(pass1.lines, vec!["rejected Product Review (2)".to_string()]);
    assert!(
        !runner
            .calls()
            .iter()
            .any(|c| c.args.iter().any(|a| a == "archive" || a == "delete")),
        "Notion rejection must never archive or delete the row"
    );

    // 4. Sync #2: row-1 becomes Approved -> export + create succeed, update-item fails mid-merge!
    *row_status.lock().unwrap() = "Approved".to_string();
    let pass2 = queue.sync_detailed();
    assert_eq!(pass2.failed, 1);
    assert_eq!(pass2.pending, 1);
    assert_eq!(
        pass2.lines,
        vec!["failed Product Review: Rate limited; retry later".to_string()]
    );

    // Temp file created during export must already be deleted.
    for p in exported_temp_paths.lock().unwrap().iter() {
        assert!(!p.exists(), "exported temp file leaked: {}", p.display());
    }

    // `reviews.json` persisted `Merging { created_page: Some("final-page-42") }` checkpoint (R-12).
    let mid_saved = queue.store().load().unwrap();
    assert_eq!(
        mid_saved[0].status,
        ProposalStatus::Merging {
            created_page: Some("final-page-42".to_string()),
        }
    );

    // 5. Sync #3: resumes from `Merging { created_page }` — MUST NOT call `pages create` a second time!
    let pass3 = queue.sync_detailed();
    assert_eq!(pass3.failed, 0);
    assert_eq!(pass3.pending, 0);
    assert_eq!(
        pass3.changes,
        vec![(
            id1.clone(),
            ReviewState::Merged {
                target: "Product Hub".to_string(),
            }
        )]
    );
    assert_eq!(
        pass3.lines,
        vec!["merged Product Review -> Product Hub".to_string()]
    );

    let all_calls = runner.calls();
    let page_creates: Vec<&RecordedCall> = all_calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["pages".to_string(), "create".to_string()])
        })
        .collect();
    assert_eq!(
        page_creates.len(),
        1,
        "R-12 crash recovery must never create the final Notion page twice"
    );
    let page_exports: Vec<&RecordedCall> = all_calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["pages".to_string(), "export".to_string()])
        })
        .collect();
    assert_eq!(page_exports.len(), 1);
    let row_updates: Vec<&RecordedCall> = all_calls
        .iter()
        .filter(|c| {
            c.args
                .starts_with(&["db".to_string(), "update-item".to_string()])
        })
        .collect();
    assert_eq!(row_updates.len(), 2);

    let final_saved = queue.store().load().unwrap();
    assert_eq!(final_saved[0].status, ProposalStatus::Merged);
    assert_eq!(final_saved[1].status, ProposalStatus::Rejected);
}

#[test]
fn rt5_notion_missing_cli_and_missing_review_db() {
    let data = TempDir::new("rt5-missing");
    let empty_path = TempDir::new("rt5-empty-path");
    let runner = FakeCliRunner::new(|_, _, _| panic!("no CLI call expected"));

    let (dbs, problems) = list_review_databases(runner.as_ref(), empty_path.path().as_os_str());
    assert!(dbs.is_empty());
    assert_eq!(problems, vec![PROBLEM_NOTION_NOT_FOUND.to_string()]);
    assert_eq!(
        format_notion_db_list_problem("auth expired"),
        "Could not list Notion databases: auth expired"
    );

    // Notion export without a configured review_db saves local brief and returns ReviewState::Local.
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Notion {
            parent: "parent-1".to_string(),
            parent_title: "Hub".to_string(),
            review_db: None,
            review_db_title: None,
        },
        review: true,
    });
    let queue = ReviewQueue::with_runner(
        runner,
        ReviewStore::new(data.path().to_path_buf()),
        settings,
        Some(OsString::from(empty_path.path())),
    );
    let id = NoteId("20261127-120000".to_string());
    assert_eq!(
        queue.propose(&id, "Local Fallback", fixed_ts(), &sample_brief()),
        ReviewState::Local
    );
    assert!(note_brief_md_path(data.path(), &id).is_file());
    assert_eq!(queue.pending_count(), 0);
}

// ============================================================================
// RT-6: Atomic reviews.json, lockfile + stale lock reclaim, --merge-reviews
//       output & exit code, and R-S4 path validation
// ============================================================================

#[test]
fn rt6_atomic_store_lockfile_and_stale_lock_reclaim() {
    let data = TempDir::new("rt6-lock");
    let fake_path = TempDir::new("rt6-lock-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let store = ReviewStore::new(data.path().to_path_buf());
    let proposal = Proposal {
        note_id: NoteId("20261127-150000".to_string()),
        title: "Ops Check".to_string(),
        created: fixed_ts(),
        backend: ProposalBackend::Obsidian {
            vault: "v1".to_string(),
            path: "RTT/Review/Ops Check — Brief.md".to_string(),
        },
        status: ProposalStatus::Pending,
    };
    store.save(&[proposal]).unwrap();

    // Atomic save leaves no `.tmp.*` sibling files and is skipped by note JSON startup scanner.
    let notes_dir = data.path().join("notes");
    let leftover_tmps: Vec<PathBuf> = fs::read_dir(&notes_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(".tmp."))
        })
        .collect();
    assert!(leftover_tmps.is_empty());
    assert!(notes_dir.join(REVIEWS_FILE_NAME).is_file());
    assert!(
        scan_recent_note_json_files(data.path(), SystemTime::now(), STARTUP_RETRY_MAX_AGE)
            .is_empty(),
        "reviews.json must be excluded from NoteRecord startup scan"
    );

    let runner = FakeCliRunner::new(|_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        if args.starts_with(&["notes".to_string(), "read".to_string()]) {
            return ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"pending"}}}"#);
        }
        panic!("unexpected call: {args:?}");
    });
    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Ops".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });
    let queue = ReviewQueue::with_runner(
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        store.clone(),
        settings,
        Some(OsString::from(fake_path.path())),
    );

    // 1. Fresh lock held by another process -> sync skips pass with zero CLI calls.
    let guard = store.try_lock().unwrap().expect("acquire fresh lock");
    assert!(guard.path().is_file());
    assert!(store.try_lock().unwrap().is_none());

    let skipped = queue.sync_detailed();
    assert!(skipped.skipped_locked);
    assert_eq!(skipped.pending, 1);
    assert_eq!(skipped.failed, 0);
    assert!(runner.calls().is_empty());

    drop(guard);
    assert!(!store.lock_path().exists());

    // 2. Stale lock older than 10 minutes (STALE_LOCK_AGE) -> reclaimed and sync runs normally.
    fs::write(store.lock_path(), b"pid=99999\n").unwrap();
    let stale_time = SystemTime::now() - (STALE_LOCK_AGE + Duration::from_secs(60));
    File::options()
        .write(true)
        .open(store.lock_path())
        .unwrap()
        .set_modified(stale_time)
        .unwrap();

    let reclaimed = queue.sync_detailed();
    assert!(!reclaimed.skipped_locked);
    assert_eq!(reclaimed.pending, 1);
    assert!(!runner.calls().is_empty());
    assert!(
        !store.lock_path().exists(),
        "lock file must be removed after sync"
    );
}

#[test]
fn rt6_merge_reviews_cli_output_and_exit_codes() {
    let data = TempDir::new("rt6-merge-cli");
    let fake_path = TempDir::new("rt6-merge-cli-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });

    // Case A: Nothing pending (no reviews.json) -> prints `pending 0` and exits 0 (true).
    let empty_queue = ReviewQueue::with_runner(
        FakeCliRunner::new(|_, _, _| panic!("no CLI call expected")),
        ReviewStore::new(data.path().to_path_buf()),
        settings.clone(),
        Some(OsString::from(fake_path.path())),
    );
    let mut buf = Vec::new();
    let ok = run_merge_reviews(&empty_queue, &mut buf).unwrap();
    assert!(ok);
    assert_eq!(String::from_utf8(buf).unwrap(), "pending 0\n");

    // Case B: Mixed merged, rejected, pending, and failed -> RV-12 lines and exit 1 (false).
    let store = ReviewStore::new(data.path().to_path_buf());
    store
        .save(&[
            Proposal {
                note_id: NoteId("n1".to_string()),
                title: "Alpha Sync".to_string(),
                created: fixed_ts(),
                backend: ProposalBackend::Obsidian {
                    vault: "v1".to_string(),
                    path: "RTT/Review/Alpha Sync — Brief.md".to_string(),
                },
                status: ProposalStatus::Pending,
            },
            Proposal {
                note_id: NoteId("n2".to_string()),
                title: "Beta Sync".to_string(),
                created: fixed_ts(),
                backend: ProposalBackend::Obsidian {
                    vault: "v1".to_string(),
                    path: "RTT/Review/Beta Sync — Brief.md".to_string(),
                },
                status: ProposalStatus::Pending,
            },
            Proposal {
                note_id: NoteId("n3".to_string()),
                title: "Gamma Sync".to_string(),
                created: fixed_ts(),
                backend: ProposalBackend::Obsidian {
                    vault: "v1".to_string(),
                    path: "RTT/Review/Gamma Sync — Brief.md".to_string(),
                },
                status: ProposalStatus::Pending,
            },
            Proposal {
                note_id: NoteId("n4".to_string()),
                title: "Delta Sync".to_string(),
                created: fixed_ts(),
                backend: ProposalBackend::Obsidian {
                    vault: "v1".to_string(),
                    path: "RTT/Review/Delta Sync — Brief.md".to_string(),
                },
                status: ProposalStatus::Pending,
            },
        ])
        .unwrap();

    let scripted: Arc<Mutex<VecDeque<Result<CliOutput, CliError>>>> = Arc::new(Mutex::new(
        VecDeque::from([
            // n1: approved -> move -> replace
            ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"approved"}}}"#),
            ok_out(r#"{"moved":true,"dst":"RTT/Decisions/Alpha Sync — Brief.md"}"#),
            ok_out(r#"{"replaced":true}"#),
            // n2: rejected -> delete
            ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"rejected"}}}"#),
            ok_out(r#"{"deleted":true}"#),
            // n3: stays pending
            ok_out(r#"{"summary":{"frontmatter":{"rtt-status":"pending"}}}"#),
            // n4: CLI failure with secret/path that must be redacted (R-15)
            err_out(
                1,
                r#"{"ok":false,"error":{"code":"IO_ERR","message":"cannot open C:\\Users\\bob\\vault\\secret.md token sk-secret999"}}"#,
            ),
        ]),
    ));
    let scripted_c = Arc::clone(&scripted);
    let runner = FakeCliRunner::new(move |_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        scripted_c
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted outcome")
    });

    let queue = ReviewQueue::with_runner(
        runner,
        store,
        settings,
        Some(OsString::from(fake_path.path())),
    );
    let mut out = Vec::new();
    let ok = run_merge_reviews(&queue, &mut out).unwrap();
    assert!(!ok, "partial failure must yield exit code 1 (false)");

    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "merged Alpha Sync -> RTT/Decisions");
    assert_eq!(lines[1], "rejected Beta Sync");
    assert!(lines[2].starts_with("failed Delta Sync: "));
    assert!(!lines[2].contains("C:\\Users\\bob"));
    assert!(!lines[2].contains("sk-secret999"));
    // Both n3 (pending) and n4 (retryable failure, stays Pending) count as pending = 2.
    assert_eq!(lines[3], "pending 2");
}

#[test]
fn rt6_rs4_obsidian_path_validation_rejects_traversal_and_absolute_paths() {
    assert_eq!(
        validate_obsidian_rel_path("RTT/Review/Meeting — Brief.md"),
        Ok("RTT/Review/Meeting — Brief.md".to_string())
    );
    assert_eq!(
        validate_obsidian_rel_path(r"RTT\Review\Meeting — Brief.md"),
        Ok("RTT/Review/Meeting — Brief.md".to_string())
    );

    for bad in [
        "",
        "   ",
        "..",
        "../outside.md",
        "RTT/../outside.md",
        "RTT/./note.md",
        "/etc/passwd",
        r"\Windows\System32\note.md",
        r"C:\Users\alice\vault\note.md",
        "D:relative.md",
        "RTT//double.md",
        "RTT/bad\nname.md",
    ] {
        assert!(
            validate_obsidian_rel_path(bad).is_err(),
            "expected R-S4 rejection for {bad:?}"
        );
    }

    // Tampered reviews.json with traversal path must be rejected BEFORE calling any CLI.
    let data = TempDir::new("rt6-rs4");
    let fake_path = TempDir::new("rt6-rs4-path");
    let _obs = create_fake_npm_cli_dir(fake_path.path(), CliKind::Obsidian);
    let runner = FakeCliRunner::new(|_prog, args, _file| {
        if args == ["--version"] {
            return ok_out("bitefoundry-obsidian 0.4.8\n");
        }
        panic!("CLI must never be invoked for an invalid Obsidian path: {args:?}");
    });

    let store = ReviewStore::new(data.path().to_path_buf());
    store
        .save(&[Proposal {
            note_id: NoteId("bad-1".to_string()),
            title: "Tampered".to_string(),
            created: fixed_ts(),
            backend: ProposalBackend::Obsidian {
                vault: "v1".to_string(),
                path: "../escape/secret.md".to_string(),
            },
            status: ProposalStatus::Pending,
        }])
        .unwrap();

    let bad_settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "../escape".to_string(),
        },
        review: true,
    });
    let queue = ReviewQueue::with_runner(
        Arc::clone(&runner) as Arc<dyn CliRunner>,
        store.clone(),
        bad_settings,
        Some(OsString::from(fake_path.path())),
    );

    // Propose with invalid configured folder refuses CLI call (still writes local brief).
    let id = NoteId("20261127-160000".to_string());
    let prop_state = queue.propose(&id, "Blocked Folder", fixed_ts(), &sample_brief());
    assert!(matches!(prop_state, ReviewState::Failed { .. }));
    assert!(note_brief_md_path(data.path(), &id).is_file());

    // Sync with tampered path in reviews.json refuses CLI call and marks Failed.
    let outcome = queue.sync_detailed();
    assert_eq!(outcome.failed, 1);
    assert_eq!(outcome.pending, 0);
    assert!(
        !runner
            .calls()
            .iter()
            .any(|c| c.args.first().map(String::as_str) == Some("notes")),
        "notes subcommand must never run for invalid path"
    );
    let after = store.load().unwrap();
    assert!(matches!(after[0].status, ProposalStatus::Failed { .. }));
}

// ============================================================================
// NI-R1: Live Obsidian CLI test in an isolated temporary vault (orchestrator runs)
// ============================================================================

#[test]
#[ignore = "NI-R1: invokes real bitefoundry-obsidian against a temp vault; run by orchestrator only"]
fn ni_r1_real_obsidian_temp_vault_review_lifecycle_and_registry_invariant() {
    let runner = SystemCliRunner;
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let bin = find_cli(CliKind::Obsidian, &path_var, &runner)
        .expect("bitefoundry-obsidian CLI must be installed on PATH for NI-R1");

    // Snapshot user's registered vaults BEFORE the test (R-T2: must never mutate registry).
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

    // Create isolated temp vault directly (NEVER call `bitefoundry-obsidian init` or `vaults add`).
    let temp_vault = TempDir::new("ni-r1-vault");
    fs::create_dir_all(temp_vault.path().join(".obsidian")).expect("create .obsidian marker");
    let temp_data = TempDir::new("ni-r1-data");

    let settings = SharedNotesSettings::new(NotesSettings {
        enabled: true,
        auto_summary: true,
        export: NotesExport::Obsidian {
            vault: temp_vault.path().to_string_lossy().into_owned(),
            vault_name: "TempNIR1".to_string(),
            folder: "RTT".to_string(),
        },
        review: true,
    });
    let queue = ReviewQueue::new(ReviewStore::new(temp_data.path().to_path_buf()), settings);

    // 1. Propose brief #1 and re-propose brief #2 for the same note (R-9).
    let id1 = NoteId("20261127-160000".to_string());
    let prop1 = queue.propose(&id1, "Weekly Planning", fixed_ts(), &sample_brief());
    assert_eq!(
        prop1,
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    let prop2 = queue.propose(&id1, "Weekly Planning", fixed_ts(), &sample_brief());
    assert_eq!(
        prop2,
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    assert_eq!(queue.pending_count(), 2);

    // 2. Sync while both are pending -> stays pending.
    let pending_sync = queue.sync_detailed();
    assert_eq!(pending_sync.failed, 0);
    assert_eq!(pending_sync.pending, 2);
    assert!(pending_sync.changes.is_empty());

    let stored = queue.store().load().expect("load reviews.json");
    assert_eq!(stored.len(), 2);
    let path1 = match &stored[0].backend {
        ProposalBackend::Obsidian { path, .. } => path.clone(),
        other => panic!("expected Obsidian backend, got {other:?}"),
    };
    let path2 = match &stored[1].backend {
        ProposalBackend::Obsidian { path, .. } => path.clone(),
        other => panic!("expected Obsidian backend, got {other:?}"),
    };
    assert_ne!(path1, path2);

    // 3. Reviewer approves brief #1 (with a manual edit) and rejects brief #2.
    let file1 = temp_vault.path().join(&path1);
    let raw1 = fs::read_to_string(&file1).expect("read brief 1 in temp vault");
    assert!(raw1.contains("rtt-status: pending"));
    let edited1 = raw1.replacen("rtt-status: pending", "rtt-status: approved", 1)
        + "\n- Human reviewer note preserved\n";
    fs::write(&file1, edited1).expect("approve brief 1");

    let file2 = temp_vault.path().join(&path2);
    let raw2 = fs::read_to_string(&file2).expect("read brief 2 in temp vault");
    let edited2 = raw2.replacen("rtt-status: pending", "rtt-status: rejected", 1);
    fs::write(&file2, edited2).expect("reject brief 2");

    // 4. Sync -> brief #1 moves to RTT/Decisions with human edit intact; brief #2 deleted to .trash/.
    let merge_sync = queue.sync_detailed();
    assert_eq!(merge_sync.failed, 0);
    assert_eq!(merge_sync.pending, 0);
    assert!(!file1.exists(), "approved brief must leave RTT/Review");
    assert!(!file2.exists(), "rejected brief must leave RTT/Review");

    let decisions_dir = temp_vault.path().join("RTT").join("Decisions");
    let merged_files: Vec<PathBuf> = fs::read_dir(&decisions_dir)
        .expect("read RTT/Decisions")
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(merged_files.len(), 1);
    let merged_content = fs::read_to_string(&merged_files[0]).expect("read merged brief");
    assert!(
        merged_content.contains("Human reviewer note preserved"),
        "human edits must survive Obsidian merge"
    );

    // 5. Propose brief #3, remove it manually, sync -> status becomes Gone (R-14).
    let id3 = NoteId("20261127-163000".to_string());
    let prop3 = queue.propose(&id3, "Disappearing Note", fixed_ts(), &sample_brief());
    assert!(matches!(prop3, ReviewState::Proposed { .. }));
    let stored_after = queue.store().load().expect("load reviews.json after prop3");
    let path3 = match &stored_after[2].backend {
        ProposalBackend::Obsidian { path, .. } => path.clone(),
        other => panic!("expected Obsidian backend, got {other:?}"),
    };
    fs::remove_file(temp_vault.path().join(&path3)).expect("manually remove brief 3");
    let gone_sync = queue.sync_detailed();
    assert_eq!(gone_sync.failed, 0);
    assert_eq!(gone_sync.pending, 0);
    let final_stored = queue.store().load().expect("load final reviews.json");
    assert_eq!(final_stored[0].status, ProposalStatus::Merged);
    assert_eq!(final_stored[1].status, ProposalStatus::Rejected);
    assert_eq!(final_stored[2].status, ProposalStatus::Gone);

    // Clean up temp dirs BEFORE asserting vault registry invariant.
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
        "NI-R1 must never mutate user's registered Obsidian vault list"
    );
}

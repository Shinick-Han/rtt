//! Behavioral pinning tests for `rtt_store::history`
//! (`docs/finaltidy-plan.md` sections 1.2, 2.1, 3, and 4.1 H-P1..H-P7).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::ThreadId;

use rtt_core::{EntryState, Lang, LogEntry, SentenceId, Speaker, Timestamp};
use rtt_store::{
    load_history_in_range, load_older_history, load_recent_history, parse_rfc3339_timestamp,
    prune_history, HistoryLoadResult, OlderHistoryLoadResult, StoreError, UtcOffset,
    HISTORY_ID_BASE, HISTORY_OLDER_ID_BASE,
};

static PIN_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = PIN_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-store-pin-{label}-{}-{seq}",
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedLog {
    thread: ThreadId,
    level: log::Level,
    target: String,
    message: String,
}

struct ThreadCaptureLogger {
    records: Mutex<Vec<CapturedLog>>,
}

impl log::Log for ThreadCaptureLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        self.records
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(CapturedLog {
                thread: std::thread::current().id(),
                level: record.level(),
                target: record.target().to_string(),
                message: format!("{}", record.args()),
            });
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<ThreadCaptureLogger> = OnceLock::new();

fn logger_handle() -> &'static ThreadCaptureLogger {
    LOGGER.get_or_init(|| ThreadCaptureLogger {
        records: Mutex::new(Vec::new()),
    })
}

fn ensure_logger_installed() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = log::set_logger(logger_handle());
        log::set_max_level(log::LevelFilter::Trace);
    });
}

fn clear_thread_logs() {
    ensure_logger_installed();
    let tid = std::thread::current().id();
    let mut guard = logger_handle()
        .records
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.retain(|r| r.thread != tid);
}

fn take_thread_logs() -> Vec<(log::Level, String, String)> {
    ensure_logger_installed();
    let tid = std::thread::current().id();
    let mut guard = logger_handle()
        .records
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut mine = Vec::new();
    let mut others = Vec::new();
    for rec in guard.drain(..) {
        if rec.thread == tid {
            mine.push((rec.level, rec.target, rec.message));
        } else {
            others.push(rec);
        }
    }
    *guard = others;
    mine
}

fn ts(rfc3339: &str) -> Timestamp {
    parse_rfc3339_timestamp(rfc3339).expect("valid rfc3339")
}

fn write_lines(path: &Path, lines: &[&str]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let mut body = lines.join("\n");
    body.push('\n');
    fs::write(path, body).expect("write jsonl");
}

fn sorted_dir_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ============================================================================
// H-P1: load_recent_history (missing dir / history is file / limit 0)
// ============================================================================

#[test]
fn pin_history_h_p1_recent_missing_dir_file_and_limit_zero() {
    // 1. Missing history directory -> empty result, no logs.
    let missing_dir = TempDir::new("h_p1_missing");
    clear_thread_logs();
    let missing_res = load_recent_history(missing_dir.path(), 10);
    assert_eq!(
        missing_res,
        HistoryLoadResult {
            entries: vec![],
            notices: vec![],
        }
    );
    assert!(take_thread_logs().is_empty());

    // 2. `history` is a regular file -> warn + notice matching OS read_dir error.
    let file_dir = TempDir::new("h_p1_file");
    let history_as_file = file_dir.path().join("history");
    fs::write(&history_as_file, "not a directory").expect("write history file");
    let expected_err = fs::read_dir(&history_as_file)
        .expect_err("read_dir on file must fail")
        .to_string();

    clear_thread_logs();
    let file_res = load_recent_history(file_dir.path(), 10);
    assert_eq!(
        file_res,
        HistoryLoadResult {
            entries: vec![],
            notices: vec![format!("Could not read history folder: {expected_err}")],
        }
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            format!("failed to read history directory: {expected_err}"),
        )]
    );

    // 3. limit == 0 short-circuits before read_dir (even when `history` is a file).
    clear_thread_logs();
    let zero_res = load_recent_history(file_dir.path(), 0);
    assert_eq!(
        zero_res,
        HistoryLoadResult {
            entries: vec![],
            notices: vec![],
        }
    );
    assert!(take_thread_logs().is_empty());
}

// ============================================================================
// H-P2: load_recent_history (3 days, mid-file limit, corrupt, dedup, non-history)
// ============================================================================

#[test]
fn pin_history_h_p2_recent_three_days_limit_midfile_corrupt_dedup_nonhistory() {
    let dir = TempDir::new("h_p2");
    let history_dir = dir.path().join("history");
    fs::create_dir_all(&history_dir).expect("create history dir");

    // Non-history files must be ignored.
    fs::write(history_dir.join("notes.txt"), "ignore me").expect("write notes.txt");
    fs::write(history_dir.join("2026-13-01.jsonl"), "{bad month\n").expect("write invalid date");

    // Day 1 (oldest): includes a malformed line that must NOT be read because limit=4 is met on Day 2.
    write_lines(
        &history_dir.join("2026-11-22.jsonl"),
        &[
            r#"{"id":1,"session":"s0","at":"2026-11-22T09:00:00.000+09:00","source":"D1-1","translation":"T1","model":"m"}"#,
            "{unread-corrupt-line",
        ],
    );

    // Day 2: 3 deduplicated rows (id=1 revised in place, speaker + lang preserved, empty translation -> None).
    write_lines(
        &history_dir.join("2026-11-23.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-23T10:00:00.000+09:00","source":"D2-1 draft","translation":"","model":"m"}"#,
            r#"{"id":2,"session":"s1","at":"2026-11-23T10:00:05.000+09:00","source":"D2-2","translation":"","model":"m","speaker":"me","lang":"en"}"#,
            r#"{"id":1,"session":"s1","at":"2026-11-23T10:00:01.000+09:00","source":"D2-1 final","translation":"T2-1","model":"m"}"#,
            r#"{"id":1,"session":"s2","at":"2026-11-23T10:00:10.000+09:00","source":"D2-3 other sess","translation":"T2-3","model":"m","speaker":"them","lang":"ja"}"#,
        ],
    );

    // Day 3 (newest): 2 valid rows + 1 blank line + 2 malformed lines (bad json + bad timestamp).
    write_lines(
        &history_dir.join("2026-11-24.jsonl"),
        &[
            "",
            r#"{"id":1,"session":"s3","at":"2026-11-24T11:00:00.000+09:00","source":"D3-1","translation":"T3-1","model":"m"}"#,
            "{malformed json",
            r#"{"id":9,"session":"s3","at":"bad-ts","source":"bad","translation":"","model":"m"}"#,
            r#"{"id":2,"session":"s3","at":"2026-11-24T11:00:05.000+09:00","source":"D3-2","translation":"T3-2","model":"m"}"#,
        ],
    );

    clear_thread_logs();
    let res = load_recent_history(dir.path(), 4);
    assert_eq!(
        res,
        HistoryLoadResult {
            entries: vec![
                LogEntry {
                    id: SentenceId(HISTORY_ID_BASE),
                    at: ts("2026-11-23T10:00:05.000+09:00"),
                    source: "D2-2".to_string(),
                    translation: None,
                    state: EntryState::Done,
                    speaker: Some(Speaker::Me),
                    lang: Some(Lang::En),
                    speaker_label: None,
                },
                LogEntry {
                    id: SentenceId(HISTORY_ID_BASE + 1),
                    at: ts("2026-11-23T10:00:10.000+09:00"),
                    source: "D2-3 other sess".to_string(),
                    translation: Some("T2-3".to_string()),
                    state: EntryState::Done,
                    speaker: Some(Speaker::Them),
                    lang: Some(Lang::Ja),
                    speaker_label: None,
                },
                LogEntry {
                    id: SentenceId(HISTORY_ID_BASE + 2),
                    at: ts("2026-11-24T11:00:00.000+09:00"),
                    source: "D3-1".to_string(),
                    translation: Some("T3-1".to_string()),
                    state: EntryState::Done,
                    speaker: None,
                    lang: None,
                    speaker_label: None,
                },
                LogEntry {
                    id: SentenceId(HISTORY_ID_BASE + 3),
                    at: ts("2026-11-24T11:00:05.000+09:00"),
                    source: "D3-2".to_string(),
                    translation: Some("T3-2".to_string()),
                    state: EntryState::Done,
                    speaker: None,
                    lang: None,
                    speaker_label: None,
                },
            ],
            notices: vec!["Skipped 2 corrupted history lines.".to_string()],
        }
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            "skipped 2 malformed history JSONL lines".to_string(),
        )]
    );
}

// ============================================================================
// H-P3: load_recent_history with two unreadable date directories
// ============================================================================

#[test]
fn pin_history_h_p3_recent_two_unreadable_date_dirs() {
    let dir = TempDir::new("h_p3");
    let history_dir = dir.path().join("history");
    let bad_24 = history_dir.join("2026-11-24.jsonl");
    let bad_23 = history_dir.join("2026-11-23.jsonl");
    fs::create_dir_all(&bad_24).expect("create bad dir 24");
    fs::create_dir_all(&bad_23).expect("create bad dir 23");

    write_lines(
        &history_dir.join("2026-11-22.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-22T08:00:00.000+09:00","source":"Fallback","translation":"Ok","model":"m"}"#,
        ],
    );

    let err_24 = fs::File::open(&bad_24)
        .expect_err("open dir 24 must fail")
        .to_string();
    let err_23 = fs::File::open(&bad_23)
        .expect_err("open dir 23 must fail")
        .to_string();

    clear_thread_logs();
    let res = load_recent_history(dir.path(), 5);
    assert_eq!(
        res,
        HistoryLoadResult {
            entries: vec![LogEntry {
                id: SentenceId(HISTORY_ID_BASE),
                at: ts("2026-11-22T08:00:00.000+09:00"),
                source: "Fallback".to_string(),
                translation: Some("Ok".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            }],
            notices: vec![format!("Could not read some history files: {err_24}")],
        }
    );
    assert_eq!(
        take_thread_logs(),
        vec![
            (
                log::Level::Warn,
                "rtt_store::history".to_string(),
                format!("failed to read history file {}: {err_24}", bad_24.display()),
            ),
            (
                log::Level::Warn,
                "rtt_store::history".to_string(),
                format!("failed to read history file {}: {err_23}", bad_23.display()),
            ),
        ]
    );
}

// ============================================================================
// H-P4: load_older_history (exact before, filtered empty file, reached_start,
//       unreadable dirs, corrupt lines)
// ============================================================================

#[test]
fn pin_history_h_p4_older_exact_before_filtered_empty_and_corrupt() {
    let dir = TempDir::new("h_p4_filter");
    let history_dir = dir.path().join("history");

    let before = ts("2026-11-23T12:00:00.000+09:00");

    // Day 3: all rows >= before -> becomes empty after filter.
    write_lines(
        &history_dir.join("2026-11-24.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-24T01:00:00.000+09:00","source":"After","translation":"A","model":"m"}"#,
        ],
    );

    // Day 2: one row < before, one row == before (must be excluded!), plus 1 corrupt line.
    write_lines(
        &history_dir.join("2026-11-23.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-23T11:59:59.999+09:00","source":"Just before","translation":"JB","model":"m"}"#,
            r#"{"id":2,"session":"s1","at":"2026-11-23T12:00:00.000+09:00","source":"Exact before","translation":"EB","model":"m"}"#,
            "{bad-json",
        ],
    );

    // Day 1: two rows < before.
    write_lines(
        &history_dir.join("2026-11-22.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-22T10:00:00.000+09:00","source":"D1-1","translation":"T1","model":"m"}"#,
            r#"{"id":2,"session":"s1","at":"2026-11-22T10:00:05.000+09:00","source":"D1-2","translation":"","model":"m"}"#,
        ],
    );

    clear_thread_logs();
    let res = load_older_history(dir.path(), before, 2);
    assert!(!res.reached_start);
    assert_eq!(
        res.notices,
        vec!["Skipped 1 corrupted history lines.".to_string()]
    );
    assert_eq!(res.entries.len(), 2);
    assert!(res.entries[0].id.0 >= HISTORY_OLDER_ID_BASE);
    assert!(res.entries[1].id.0 > res.entries[0].id.0);

    #[derive(Debug, PartialEq, Eq)]
    struct PinnedEntryFields<'a> {
        at: Timestamp,
        source: &'a str,
        translation: Option<&'a str>,
        state: EntryState,
        speaker: Option<Speaker>,
        lang: Option<Lang>,
    }

    // Verify all deterministic fields of entries.
    let normalized: Vec<PinnedEntryFields<'_>> = res
        .entries
        .iter()
        .map(|e| PinnedEntryFields {
            at: e.at,
            source: e.source.as_str(),
            translation: e.translation.as_deref(),
            state: e.state,
            speaker: e.speaker,
            lang: e.lang,
        })
        .collect();
    assert_eq!(
        normalized,
        vec![
            PinnedEntryFields {
                at: ts("2026-11-22T10:00:05.000+09:00"),
                source: "D1-2",
                translation: None,
                state: EntryState::Done,
                speaker: None,
                lang: None,
            },
            PinnedEntryFields {
                at: ts("2026-11-23T11:59:59.999+09:00"),
                source: "Just before",
                translation: Some("JB"),
                state: EntryState::Done,
                speaker: None,
                lang: None,
            },
        ]
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            "skipped 1 malformed history JSONL lines".to_string(),
        )]
    );
}

#[test]
fn pin_history_h_p4_older_reached_start_at_limit_vs_limit_plus_one() {
    let before = ts("2026-11-25T00:00:00.000+09:00");

    // Case A: collected == limit (2 entries on newest day, empty older day) -> reached_start = true.
    {
        let dir = TempDir::new("h_p4_exact_limit");
        let history_dir = dir.path().join("history");
        write_lines(
            &history_dir.join("2026-11-24.jsonl"),
            &[
                r#"{"id":1,"session":"s1","at":"2026-11-24T10:00:00.000+09:00","source":"A1","translation":"TA1","model":"m"}"#,
                r#"{"id":2,"session":"s1","at":"2026-11-24T10:00:01.000+09:00","source":"A2","translation":"TA2","model":"m"}"#,
            ],
        );
        fs::write(history_dir.join("2026-11-23.jsonl"), "").expect("write empty day");

        clear_thread_logs();
        let res = load_older_history(dir.path(), before, 2);
        assert!(res.reached_start);
        assert!(res.notices.is_empty());
        assert!(take_thread_logs().is_empty());
        assert_eq!(res.entries.len(), 2);
        assert!(res.entries[0].id.0 >= HISTORY_OLDER_ID_BASE);
        assert!(res.entries[1].id.0 > res.entries[0].id.0);
        let sources: Vec<&str> = res.entries.iter().map(|e| e.source.as_str()).collect();
        assert_eq!(sources, vec!["A1", "A2"]);
    }

    // Case B: newest day alone has `limit` (2) rows, older day has 1 more row -> collected == limit + 1 (3)
    // Must continue past newest day so `reached_start == false` (pins `collected > limit` stop rule).
    {
        let dir = TempDir::new("h_p4_limit_plus_one");
        let history_dir = dir.path().join("history");
        write_lines(
            &history_dir.join("2026-11-24.jsonl"),
            &[
                r#"{"id":1,"session":"s1","at":"2026-11-24T10:00:00.000+09:00","source":"B1","translation":"TB1","model":"m"}"#,
                r#"{"id":2,"session":"s1","at":"2026-11-24T10:00:01.000+09:00","source":"B2","translation":"TB2","model":"m"}"#,
            ],
        );
        write_lines(
            &history_dir.join("2026-11-23.jsonl"),
            &[
                r#"{"id":1,"session":"s1","at":"2026-11-23T10:00:00.000+09:00","source":"B0","translation":"TB0","model":"m"}"#,
            ],
        );

        clear_thread_logs();
        let res = load_older_history(dir.path(), before, 2);
        assert!(!res.reached_start);
        assert!(res.notices.is_empty());
        assert!(take_thread_logs().is_empty());
        assert_eq!(res.entries.len(), 2);
        assert!(res.entries[0].id.0 >= HISTORY_OLDER_ID_BASE);
        assert!(res.entries[1].id.0 > res.entries[0].id.0);
        let sources: Vec<&str> = res.entries.iter().map(|e| e.source.as_str()).collect();
        assert_eq!(sources, vec!["B1", "B2"]);

        // limit == 0 with older rows -> empty entries, reached_start = false.
        let zero_more = load_older_history(dir.path(), before, 0);
        assert!(zero_more.entries.is_empty());
        assert!(!zero_more.reached_start);
        assert!(zero_more.notices.is_empty());

        // limit == 0 with no older rows -> empty entries, reached_start = true.
        let zero_start = load_older_history(dir.path(), ts("2026-11-23T10:00:00.000+09:00"), 0);
        assert!(zero_start.entries.is_empty());
        assert!(zero_start.reached_start);
        assert!(zero_start.notices.is_empty());
    }
}

#[test]
fn pin_history_h_p4_older_two_unreadable_date_dirs() {
    let dir = TempDir::new("h_p4_unreadable");
    let history_dir = dir.path().join("history");
    let bad_24 = history_dir.join("2026-11-24.jsonl");
    let bad_23 = history_dir.join("2026-11-23.jsonl");
    fs::create_dir_all(&bad_24).expect("create bad dir 24");
    fs::create_dir_all(&bad_23).expect("create bad dir 23");
    write_lines(
        &history_dir.join("2026-11-22.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-22T09:00:00.000+09:00","source":"Old ok","translation":"Tr","model":"m"}"#,
        ],
    );

    let err_24 = fs::File::open(&bad_24)
        .expect_err("open dir 24 must fail")
        .to_string();
    let err_23 = fs::File::open(&bad_23)
        .expect_err("open dir 23 must fail")
        .to_string();

    clear_thread_logs();
    let res = load_older_history(dir.path(), ts("2026-11-25T00:00:00.000+09:00"), 5);
    assert!(res.reached_start);
    assert_eq!(res.entries.len(), 1);
    assert_eq!(res.entries[0].source, "Old ok");
    assert_eq!(
        res.notices,
        vec![format!("Could not read some history files: {err_24}")]
    );
    assert_eq!(
        take_thread_logs(),
        vec![
            (
                log::Level::Warn,
                "rtt_store::history".to_string(),
                format!("failed to read history file {}: {err_24}", bad_24.display()),
            ),
            (
                log::Level::Warn,
                "rtt_store::history".to_string(),
                format!("failed to read history file {}: {err_23}", bad_23.display()),
            ),
        ]
    );
}

// ============================================================================
// H-P5: load_older_history (missing dir / history is file)
// ============================================================================

#[test]
fn pin_history_h_p5_older_missing_dir_and_history_is_file() {
    let before = ts("2026-11-25T00:00:00.000+09:00");

    // 1. Missing directory -> empty + reached_start = true, no logs.
    let missing_dir = TempDir::new("h_p5_missing");
    clear_thread_logs();
    let missing_res = load_older_history(missing_dir.path(), before, 10);
    assert_eq!(
        missing_res,
        OlderHistoryLoadResult {
            entries: vec![],
            reached_start: true,
            notices: vec![],
        }
    );
    assert!(take_thread_logs().is_empty());

    // 2. `history` is a regular file -> reached_start = true + notice + warn.
    let file_dir = TempDir::new("h_p5_file");
    let history_as_file = file_dir.path().join("history");
    fs::write(&history_as_file, "not a directory").expect("write history file");
    let expected_err = fs::read_dir(&history_as_file)
        .expect_err("read_dir on file must fail")
        .to_string();

    clear_thread_logs();
    let file_res = load_older_history(file_dir.path(), before, 10);
    assert_eq!(
        file_res,
        OlderHistoryLoadResult {
            entries: vec![],
            reached_start: true,
            notices: vec![format!("Could not read history folder: {expected_err}")],
        }
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            format!("failed to read history directory: {expected_err}"),
        )]
    );
}

// ============================================================================
// H-P6: load_history_in_range
// ============================================================================

#[test]
fn pin_history_h_p6_range_inverted_missing_and_history_is_file() {
    let from = ts("2026-11-24T00:00:00.000Z");
    let to = ts("2026-11-24T23:59:59.000Z");

    // 1. Missing directory -> Ok(empty), no logs.
    let missing_dir = TempDir::new("h_p6_missing");
    clear_thread_logs();
    let missing_res = load_history_in_range(missing_dir.path(), from, to).expect("missing ok");
    assert_eq!(missing_res, Vec::<LogEntry>::new());
    assert!(take_thread_logs().is_empty());

    // 2. `history` is a regular file:
    let file_dir = TempDir::new("h_p6_file");
    let history_as_file = file_dir.path().join("history");
    fs::write(&history_as_file, "not a dir").expect("write file");
    let expected_kind = fs::read_dir(&history_as_file)
        .expect_err("read_dir on file must fail")
        .kind();

    // 2a. Inverted range (`from > to`) returns Ok(empty) before touching fs.
    clear_thread_logs();
    let inv = load_history_in_range(file_dir.path(), to, from).expect("inverted ok");
    assert_eq!(inv, Vec::<LogEntry>::new());
    assert!(take_thread_logs().is_empty());

    // 2b. Normal range returns StoreError::Io { path: history_dir, source } with no logs.
    clear_thread_logs();
    let err = load_history_in_range(file_dir.path(), from, to).expect_err("must fail");
    match err {
        StoreError::Io { path, source } => {
            assert_eq!(path, history_as_file);
            assert_eq!(source.kind(), expected_kind);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_history_h_p6_range_calendar_boundary_cross_session_dedup_and_corrupt() {
    let dir = TempDir::new("h_p6_range");
    let history_dir = dir.path().join("history");
    fs::create_dir_all(&history_dir).expect("create history dir");

    let from = ts("2026-11-24T00:00:00.000Z");
    let to = ts("2026-11-24T23:59:59.000Z");

    // Outside +/-1 day around 2026-11-24 UTC -> directories at 11-22 and 11-26 must be skipped.
    fs::create_dir_all(history_dir.join("2026-11-22.jsonl")).expect("create out-of-range dir low");
    fs::create_dir_all(history_dir.join("2026-11-26.jsonl")).expect("create out-of-range dir high");
    fs::write(history_dir.join("readme.txt"), "non-history").expect("write readme");

    // 2026-11-23 (-1 day boundary): included! Contains s1 id=1 draft (revised on 11-24) + out-of-range row.
    write_lines(
        &history_dir.join("2026-11-23.jsonl"),
        &[
            r#"{"id":1,"session":"s1","at":"2026-11-23T23:59:59.999Z","source":"Too early","translation":"","model":"m"}"#,
            r#"{"id":2,"session":"s1","at":"2026-11-24T00:00:00.000Z","source":"Cross draft","translation":"","model":"m"}"#,
        ],
    );

    // 2026-11-24: revises s1 id=2 in place across files, adds legacy (no session) and empty-session rows + 1 corrupt line.
    write_lines(
        &history_dir.join("2026-11-24.jsonl"),
        &[
            r#"{"id":2,"session":"s1","at":"2026-11-24T00:01:00.000Z","source":"Cross final","translation":"CF","model":"m"}"#,
            r#"{"id":7,"at":"2026-11-24T06:00:00.000Z","source":"Legacy day24","translation":"L24","model":"m"}"#,
            r#"{"id":8,"session":"","at":"2026-11-24T07:00:00.000Z","source":"Empty sess day24","translation":"E24","model":"m"}"#,
            "{malformed-range-line",
        ],
    );

    // 2026-11-25 (+1 day boundary): included! Same legacy id=7 and empty-session id=8 do NOT collapse across files.
    write_lines(
        &history_dir.join("2026-11-25.jsonl"),
        &[
            r#"{"id":7,"at":"2026-11-24T23:59:00.000Z","source":"Legacy day25","translation":"L25","model":"m"}"#,
            r#"{"id":8,"session":"","at":"2026-11-24T23:59:59.000Z","source":"Empty sess day25","translation":"E25","model":"m"}"#,
            r#"{"id":9,"session":"s1","at":"2026-11-24T23:59:59.001Z","source":"Too late","translation":"","model":"m"}"#,
        ],
    );

    clear_thread_logs();
    let entries = load_history_in_range(dir.path(), from, to).expect("load range");
    assert_eq!(
        entries,
        vec![
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE),
                at: ts("2026-11-24T00:01:00.000Z"),
                source: "Cross final".to_string(),
                translation: Some("CF".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE + 1),
                at: ts("2026-11-24T06:00:00.000Z"),
                source: "Legacy day24".to_string(),
                translation: Some("L24".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE + 2),
                at: ts("2026-11-24T07:00:00.000Z"),
                source: "Empty sess day24".to_string(),
                translation: Some("E24".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE + 3),
                at: ts("2026-11-24T23:59:00.000Z"),
                source: "Legacy day25".to_string(),
                translation: Some("L25".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE + 4),
                at: ts("2026-11-24T23:59:59.000Z"),
                source: "Empty sess day25".to_string(),
                translation: Some("E25".to_string()),
                state: EntryState::Done,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
        ]
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            "skipped 1 malformed history JSONL lines while reading range".to_string(),
        )]
    );
}

#[test]
fn pin_history_h_p6_range_unreadable_date_file() {
    let dir = TempDir::new("h_p6_unreadable");
    let history_dir = dir.path().join("history");
    let bad_path = history_dir.join("2026-11-24.jsonl");
    fs::create_dir_all(&bad_path).expect("create unreadable date dir");

    let expected_kind = fs::File::open(&bad_path)
        .expect_err("open dir must fail")
        .kind();

    let from = ts("2026-11-24T00:00:00.000Z");
    let to = ts("2026-11-24T23:59:59.000Z");

    clear_thread_logs();
    let err = load_history_in_range(dir.path(), from, to).expect_err("must fail");
    match err {
        StoreError::Io { path, source } => {
            assert_eq!(path, bad_path);
            assert_eq!(source.kind(), expected_kind);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }
    assert!(take_thread_logs().is_empty());
}

// ============================================================================
// H-P7: prune_history
// ============================================================================

#[test]
fn pin_history_h_p7_prune_zero_retention_missing_and_history_is_file() {
    let now = ts("2026-11-24T12:00:00.000+09:00");

    // 1. Missing directory -> Ok(0), no logs.
    let missing_dir = TempDir::new("h_p7_missing");
    clear_thread_logs();
    assert_eq!(
        prune_history(missing_dir.path(), now, kst(), 7).expect("ok"),
        0
    );
    assert!(take_thread_logs().is_empty());

    // 2. `history` is a regular file:
    let file_dir = TempDir::new("h_p7_file");
    let history_as_file = file_dir.path().join("history");
    fs::write(&history_as_file, "not a dir").expect("write file");
    let expected_kind = fs::read_dir(&history_as_file)
        .expect_err("read_dir on file must fail")
        .kind();

    // 2a. retention_days == 0 returns Ok(0) before touching fs.
    clear_thread_logs();
    assert_eq!(
        prune_history(file_dir.path(), now, kst(), 0).expect("ok"),
        0
    );
    assert!(take_thread_logs().is_empty());

    // 2b. retention_days > 0 returns StoreError::Io { path: history_dir, source }, no logs.
    clear_thread_logs();
    let err = prune_history(file_dir.path(), now, kst(), 7).expect_err("must fail");
    match err {
        StoreError::Io { path, source } => {
            assert_eq!(path, history_as_file);
            assert_eq!(source.kind(), expected_kind);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_history_h_p7_prune_mixed_old_and_new_files() {
    let dir = TempDir::new("h_p7_mixed");
    let history_dir = dir.path().join("history");
    fs::create_dir_all(&history_dir).expect("create history dir");

    fs::write(history_dir.join("2026-11-16.jsonl"), "").expect("8d old");
    fs::write(history_dir.join("2026-11-17.jsonl"), "").expect("7d old");
    fs::write(history_dir.join("2026-11-18.jsonl"), "").expect("6d old");
    fs::write(history_dir.join("2026-11-24.jsonl"), "").expect("0d old");
    fs::write(history_dir.join("notes.txt"), "keep").expect("notes");
    fs::write(history_dir.join("2026-13-01.jsonl"), "keep").expect("bad month");

    let now = ts("2026-11-24T12:00:00.000+09:00");
    clear_thread_logs();
    let removed = prune_history(dir.path(), now, kst(), 7).expect("prune ok");
    assert_eq!(removed, 2);
    assert_eq!(
        sorted_dir_names(&history_dir),
        vec![
            "2026-11-18.jsonl".to_string(),
            "2026-11-24.jsonl".to_string(),
            "2026-13-01.jsonl".to_string(),
            "notes.txt".to_string(),
        ]
    );
    assert!(take_thread_logs().is_empty());
}

#[test]
fn pin_history_h_p7_prune_remove_failure_directory() {
    let dir = TempDir::new("h_p7_fail");
    let history_dir = dir.path().join("history");
    let bad_dir = history_dir.join("2026-11-10.jsonl");
    fs::create_dir_all(&bad_dir).expect("create bad dir");
    fs::write(history_dir.join("2026-11-12.jsonl"), "").expect("old removable");
    fs::write(history_dir.join("2026-11-24.jsonl"), "").expect("recent keep");

    let remove_err = fs::remove_file(&bad_dir).expect_err("remove_file on dir must fail");
    let expected_kind = remove_err.kind();
    let expected_msg = remove_err.to_string();

    let now = ts("2026-11-24T12:00:00.000+09:00");
    clear_thread_logs();
    let err = prune_history(dir.path(), now, kst(), 7).expect_err("must fail");
    match err {
        StoreError::Io { path, source } => {
            assert_eq!(path, bad_dir);
            assert_eq!(source.kind(), expected_kind);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }

    // Other old file was still deleted; recent file and failed directory remain.
    assert_eq!(
        sorted_dir_names(&history_dir),
        vec![
            "2026-11-10.jsonl".to_string(),
            "2026-11-24.jsonl".to_string(),
        ]
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_store::history".to_string(),
            format!(
                "failed to prune history file {}: {expected_msg}",
                bad_dir.display()
            ),
        )]
    );
}

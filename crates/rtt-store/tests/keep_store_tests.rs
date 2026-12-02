//! Tests for `load_older_history`, `load_history_in_range`, and Markdown live export
//! (`docs/keep-plan.md` sections 3.2 and 6).

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::{EntryState, LogEntry, SaveOutcome, SentenceId, Speaker, Timestamp};
use rtt_store::{
    default_saved_dir, live_save_file_stem, load_history_in_range, load_older_history,
    local_day_bounds, range_summary_file_stem, render_live_markdown, render_range_summary_markdown,
    save_live_entries, save_range_summary_markdown, DataStore, RangeSummaryFile, UtcOffset,
    HISTORY_ID_BASE, HISTORY_OLDER_ID_BASE,
};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-store-keep-{prefix}-{}-{seq}",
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

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, ms: u16) -> Timestamp {
    let date = Date::from_calendar_date(year, Month::try_from(month).unwrap(), day).unwrap();
    let time = Time::from_hms_milli(hour, min, sec, ms).unwrap();
    let dt: OffsetDateTime = PrimitiveDateTime::new(date, time).assume_offset(kst());
    Timestamp::from_millis((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

#[test]
fn load_older_history_spans_multiple_days_with_boundary_limit_corrupt_lines_and_reached_start() {
    let dir = TempDir::new("older_multi_day");
    let store = DataStore::with_offset(dir.path(), "sess-a", kst());

    // Day 1: 2026-11-27 (3 entries)
    let d1_1 = ts_kst(2026, 11, 27, 10, 0, 1, 0);
    let d1_2 = ts_kst(2026, 11, 27, 10, 0, 2, 0);
    let d1_3 = ts_kst(2026, 11, 27, 10, 0, 3, 0);
    store
        .append_history(SentenceId(1), d1_1, "D1-1", "번역1", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), d1_2, "D1-2", "번역2", "m")
        .unwrap();
    store
        .append_history(SentenceId(3), d1_3, "D1-3", "번역3", "m")
        .unwrap();

    // Day 2: 2026-11-28 (2 entries, with revision + corrupt lines)
    let d2_1 = ts_kst(2026, 11, 28, 12, 0, 1, 0);
    let d2_2 = ts_kst(2026, 11, 28, 12, 0, 2, 0);
    store
        .append_history(SentenceId(1), d2_1, "D2-1 draft", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(1), d2_1, "D2-1 final", "수정번역", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), d2_2, "D2-2", "번역4", "m")
        .unwrap();

    // Inject corrupt JSON and invalid RFC3339 lines into Day 2 file.
    let day2_path = dir.path().join("history").join("2026-11-28.jsonl");
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&day2_path)
            .unwrap();
        writeln!(f, "{{not valid json").unwrap();
        writeln!(
            f,
            r#"{{"id":99,"session":"sess-a","at":"not-a-timestamp","source":"bad","translation":"","model":"m"}}"#
        )
        .unwrap();
    }

    // Day 3: 2026-11-29 (3 entries)
    let d3_1 = ts_kst(2026, 11, 29, 14, 0, 1, 0);
    let d3_2 = ts_kst(2026, 11, 29, 14, 0, 2, 0);
    let d3_3 = ts_kst(2026, 11, 29, 14, 0, 3, 0);
    store
        .append_history(SentenceId(1), d3_1, "D3-1", "번역5", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), d3_2, "D3-2", "번역6", "m")
        .unwrap();
    store
        .append_history(SentenceId(3), d3_3, "D3-3", "번역7", "m")
        .unwrap();

    // Page 1: before = d3_2 (exact boundary d3_2 must be excluded -> only at < d3_2).
    let page1 = load_older_history(dir.path(), d3_2, 3);
    assert!(!page1.reached_start);
    let sources1: Vec<&str> = page1.entries.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(sources1, vec!["D2-1 final", "D2-2", "D3-1"]);
    assert!(page1.entries.iter().all(|e| e.at < d3_2));
    assert_eq!(page1.entries[0].translation.as_deref(), Some("수정번역"));

    // Page 2: before = page1[0].at (= d2_1), limit = 3 -> gets exact remaining 3 entries on Day 1.
    let page2 = load_older_history(dir.path(), page1.entries[0].at, 3);
    assert!(
        page2.reached_start,
        "exact 3 remaining entries with no older items must set reached_start=true"
    );
    let sources2: Vec<&str> = page2.entries.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(sources2, vec!["D1-1", "D1-2", "D1-3"]);
    assert!(page2.entries.iter().all(|e| e.at < d2_1));

    // Page 3: before = d1_1 -> empty + reached_start=true.
    let page3 = load_older_history(dir.path(), d1_1, 10);
    assert!(page3.entries.is_empty());
    assert!(page3.reached_start);

    // Every synthetic SentenceId across pages is unique and in HISTORY_OLDER_ID_BASE range.
    let all_ids: Vec<SentenceId> = page1
        .entries
        .iter()
        .chain(page2.entries.iter())
        .map(|e| e.id)
        .collect();
    let unique: HashSet<SentenceId> = all_ids.iter().copied().collect();
    assert_eq!(unique.len(), all_ids.len());
    for id in all_ids {
        assert!(id.0 >= HISTORY_OLDER_ID_BASE);
        assert_ne!(id.0, HISTORY_ID_BASE);
    }

    // limit = 0 reports reached_start=false when older entries exist, true when none exist.
    let zero_with_more = load_older_history(dir.path(), d3_2, 0);
    assert!(zero_with_more.entries.is_empty());
    assert!(!zero_with_more.reached_start);

    let zero_at_start = load_older_history(dir.path(), d1_1, 0);
    assert!(zero_at_start.entries.is_empty());
    assert!(zero_at_start.reached_start);

    // Missing history directory returns empty + reached_start=true.
    let empty_dir = TempDir::new("older_missing");
    let missing = load_older_history(empty_dir.path(), d3_3, 300);
    assert!(missing.entries.is_empty());
    assert!(missing.reached_start);
}

#[test]
fn load_history_in_range_includes_exact_boundaries_dedups_and_skips_corrupt() {
    let dir = TempDir::new("range_dedup");
    let store = DataStore::with_offset(dir.path(), "sess-x", kst());

    let t_before = ts_kst(2026, 11, 28, 23, 59, 58, 999);
    let t_from = ts_kst(2026, 11, 28, 23, 59, 59, 0);
    let t_midnight = ts_kst(2026, 11, 29, 0, 0, 1, 0);
    let t_to = ts_kst(2026, 11, 29, 0, 5, 0, 0);
    let t_after = ts_kst(2026, 11, 29, 0, 5, 0, 1);

    store
        .append_history(SentenceId(1), t_before, "Too early", "이전", "m")
        .unwrap();
    // Same (sess-x, id=2) first recorded right before midnight, then revised after midnight.
    store
        .append_history(SentenceId(2), t_from, "Midnight draft", "", "m")
        .unwrap();
    store
        .append_history(
            SentenceId(2),
            t_midnight,
            "Midnight final",
            "자정 번역",
            "m",
        )
        .unwrap();
    store
        .append_history(SentenceId(3), t_from, "Exact from", "시작", "m")
        .unwrap();
    store
        .append_history(SentenceId(4), t_to, "Exact to", "끝", "m")
        .unwrap();
    store
        .append_history(SentenceId(5), t_after, "Too late", "이후", "m")
        .unwrap();

    // Legacy lines without `session` on two different days sharing id=7 must NOT collapse across days.
    let day1 = dir.path().join("history").join("2026-11-28.jsonl");
    let day2 = dir.path().join("history").join("2026-11-29.jsonl");
    {
        let mut f1 = fs::OpenOptions::new().append(true).open(&day1).unwrap();
        writeln!(
            f1,
            r#"{{"id":7,"at":"2026-11-28T23:59:59.500+09:00","source":"Legacy day1","translation":"구1","model":"m"}}"#
        )
        .unwrap();
        writeln!(f1, "corrupt-line").unwrap();
    }
    {
        let mut f2 = fs::OpenOptions::new().append(true).open(&day2).unwrap();
        writeln!(
            f2,
            r#"{{"id":7,"at":"2026-11-29T00:00:05.000+09:00","source":"Legacy day2","translation":"구2","model":"m"}}"#
        )
        .unwrap();
    }

    let entries = load_history_in_range(dir.path(), t_from, t_to).expect("load range");
    let sources: Vec<&str> = entries.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(
        sources,
        vec![
            "Midnight final",
            "Exact from",
            "Legacy day1",
            "Exact to",
            "Legacy day2",
        ]
    );
    assert_eq!(entries[0].translation.as_deref(), Some("자정 번역"));

    // Inverted range returns empty.
    let inverted = load_history_in_range(dir.path(), t_to, t_from).expect("inverted");
    assert!(inverted.is_empty());
}

#[test]
fn render_live_markdown_matches_spec_snapshot_and_rules() {
    let entries = vec![
        LogEntry {
            id: SentenceId(1),
            at: ts_kst(2026, 11, 29, 14, 36, 5, 0),
            source: "That's a great point about the build.".to_string(),
            translation: Some("빌드에 대해 좋은 지적이에요.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: ts_kst(2026, 11, 29, 14, 36, 12, 0),
            source: "나는 내일 다시 해 볼게.".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(3),
            at: ts_kst(2026, 11, 29, 14, 38, 0, 0),
            source: "Sounds good to me.".to_string(),
            translation: Some("좋아요.".to_string()),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(4),
            at: ts_kst(2026, 11, 29, 14, 40, 10, 0),
            source: "Could not translate this line.".to_string(),
            translation: Some("stale partial should be omitted".to_string()),
            state: EntryState::Failed,
            speaker: Some(Speaker::Unknown),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(5),
            at: ts_kst(2026, 11, 29, 15, 10, 0, 0),
            source: "Line with\nnewline.".to_string(),
            translation: Some("   ".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ];

    let md = render_live_markdown(&entries, kst());
    let expected = concat!(
        "# Live 2026-11-29 14:36\u{2013}15:10\n",
        "\n",
        "- **14:36:05** That's a great point about the build.\n",
        "  빌드에 대해 좋은 지적이에요.\n",
        "- **14:36:12** (Me) 나는 내일 다시 해 볼게.\n",
        "- **14:38:00** Sounds good to me.\n",
        "  좋아요.\n",
        "- **14:40:10** Could not translate this line.\n",
        "- **15:10:00** Line with newline.\n",
    );
    assert_eq!(md, expected);
    assert_eq!(
        live_save_file_stem(entries[0].at, entries[4].at, kst()),
        "Live 2026-11-29 1436-1510"
    );
}

#[test]
fn save_live_file_naming_duplicates_folder_creation_empty_and_write_failure() {
    let root = TempDir::new("save_files");
    let saved_dir = root.path().join("nested").join("Saved");

    // 1. Empty slice returns SaveOutcome::Empty and does NOT create saved_dir.
    assert_eq!(
        save_live_entries(&saved_dir, &[], kst()),
        SaveOutcome::Empty
    );
    assert!(!saved_dir.exists());

    let entries = vec![
        LogEntry {
            id: SentenceId(1),
            at: ts_kst(2026, 11, 29, 14, 36, 5, 0),
            source: "First line.".to_string(),
            translation: Some("첫 줄.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: ts_kst(2026, 11, 29, 15, 10, 42, 0),
            source: "Last line.".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
    ];

    // 2. First write creates Saved folder and writes `Live 2026-11-29 1436-1510.md`.
    let out1 = save_live_entries(&saved_dir, &entries, kst());
    let path1 = match out1 {
        SaveOutcome::Saved { path, lines } => {
            assert_eq!(lines, 2);
            PathBuf::from(path)
        }
        other => panic!("expected Saved, got {other:?}"),
    };
    assert_eq!(
        path1.file_name().and_then(|s| s.to_str()),
        Some("Live 2026-11-29 1436-1510.md")
    );
    assert_eq!(
        fs::read_to_string(&path1).unwrap(),
        render_live_markdown(&entries, kst())
    );

    // 3. Second and third writes append ` (2)` and ` (3)`.
    let out2 = save_live_entries(&saved_dir, &entries, kst());
    let path2 = match out2 {
        SaveOutcome::Saved { path, lines } => {
            assert_eq!(lines, 2);
            PathBuf::from(path)
        }
        other => panic!("expected Saved (2), got {other:?}"),
    };
    assert_eq!(
        path2.file_name().and_then(|s| s.to_str()),
        Some("Live 2026-11-29 1436-1510 (2).md")
    );

    let out3 = save_live_entries(&saved_dir, &entries, kst());
    let path3 = match out3 {
        SaveOutcome::Saved { path, lines } => {
            assert_eq!(lines, 2);
            PathBuf::from(path)
        }
        other => panic!("expected Saved (3), got {other:?}"),
    };
    assert_eq!(
        path3.file_name().and_then(|s| s.to_str()),
        Some("Live 2026-11-29 1436-1510 (3).md")
    );

    // No temporary files remain in saved_dir.
    let names: Vec<String> = fs::read_dir(&saved_dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|n| !n.contains(".tmp.")));

    // 4. Write failure when saved_dir is blocked by an existing regular file.
    let blocked = root.path().join("not_a_dir");
    fs::write(&blocked, "blocker").unwrap();
    let failed = save_live_entries(&blocked, &entries, kst());
    match failed {
        SaveOutcome::Failed { message } => assert!(!message.is_empty()),
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn default_saved_dir_and_local_day_bounds() {
    let root = TempDir::new("default_saved");
    let profile = root.path().join("profile");
    let data_dir = root.path().join("data");
    fs::create_dir_all(&profile).unwrap();

    // Without Documents folder, falls back to <data_dir>\Saved.
    assert_eq!(
        default_saved_dir(Some(&profile), &data_dir),
        data_dir.join("Saved")
    );
    assert_eq!(default_saved_dir(None, &data_dir), data_dir.join("Saved"));

    // With Documents folder present, uses <profile>\Documents\RTT\Saved.
    fs::create_dir_all(profile.join("Documents")).unwrap();
    assert_eq!(
        default_saved_dir(Some(&profile), &data_dir),
        profile.join("Documents").join("RTT").join("Saved")
    );

    // local_day_bounds returns [00:00:00.000, 23:59:59.999] in local offset.
    let now = ts_kst(2026, 11, 29, 14, 36, 5, 123);
    let (start, end) = local_day_bounds(now, kst());
    assert_eq!(start, ts_kst(2026, 11, 29, 0, 0, 0, 0));
    assert_eq!(end, ts_kst(2026, 11, 29, 23, 59, 59, 999));
}

#[test]
fn range_summary_markdown_filename_contents_collision_and_multiday() {
    let from = ts_kst(2026, 11, 29, 14, 2, 10, 0);
    let to = ts_kst(2026, 11, 29, 14, 35, 45, 0);
    let created = ts_kst(2026, 11, 29, 14, 36, 0, 0);

    assert_eq!(
        range_summary_file_stem(from, to, kst()),
        "Summary 2026-11-29 1402-1435"
    );
    // Swapped endpoints normalize cleanly.
    assert_eq!(
        range_summary_file_stem(to, from, kst()),
        "Summary 2026-11-29 1402-1435"
    );

    let day1 = ts_kst(2026, 11, 28, 23, 40, 0, 0);
    let day2 = ts_kst(2026, 11, 29, 0, 15, 0, 0);
    assert_eq!(
        range_summary_file_stem(day1, day2, kst()),
        "Summary 2026-11-28 2340-2026-11-29 0015"
    );

    let summary = RangeSummaryFile {
        from,
        to,
        title: "Range 14:02\u{2013}14:35".to_string(),
        created_at: created,
        model: "gpt-5-mini".to_string(),
        markdown: "## Decisions\n- Ship timeline phase 1.".to_string(),
    };
    let rendered = render_range_summary_markdown(&summary, kst());
    assert_eq!(
        rendered,
        "# Range 14:02\u{2013}14:35\n\
         \n\
         - Range: 2026-11-29 14:02\u{2013}14:35\n\
         - Created: 2026-11-29 14:36\n\
         - Model: gpt-5-mini\n\
         \n\
         ## Decisions\n\
         - Ship timeline phase 1.\n"
    );

    let root = TempDir::new("range_summary_save");
    let saved_dir = root.path().join("Saved");

    let first = save_range_summary_markdown(&saved_dir, &summary, kst());
    let first_path = match first {
        SaveOutcome::Saved { path, lines } => {
            assert_eq!(lines, rendered.lines().count());
            PathBuf::from(path)
        }
        other => panic!("expected Saved, got {other:?}"),
    };
    assert_eq!(
        first_path.file_name().and_then(|n| n.to_str()),
        Some("Summary 2026-11-29 1402-1435.md")
    );
    assert_eq!(fs::read_to_string(&first_path).unwrap(), rendered);

    // Second save for the same range avoids overwriting via " (2).md".
    let second = save_range_summary_markdown(&saved_dir, &summary, kst());
    let second_path = match second {
        SaveOutcome::Saved { path, .. } => PathBuf::from(path),
        other => panic!("expected Saved, got {other:?}"),
    };
    assert_eq!(
        second_path.file_name().and_then(|n| n.to_str()),
        Some("Summary 2026-11-29 1402-1435 (2).md")
    );
}

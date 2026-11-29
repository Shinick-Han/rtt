//! Tests for read-only previous note loading (`docs/keep-plan.md` sections 3.2 and 6).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::{Keynote, NoteId, NotesExport, ReviewState, SummaryState, Timestamp};
use rtt_notes::{
    load_previous_note, note_json_path, note_md_path, notes_dir, save_note, NoteRecord, UtcOffset,
    PREVIOUS_NOTE_MAX_AGE_MS, REVIEWS_FILE_NAME,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-notes-prev-{prefix}-{}-{seq}",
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

#[test]
fn load_previous_note_picks_most_recent_valid_note_and_never_modifies_files() {
    let dir = TempDir::new("pick_recent");
    let now = Timestamp::from_millis(1_795_930_000_000);

    // Older note (2 hours ago)
    let mut older = NoteRecord::new(
        NoteId("20261129-120000".to_string()),
        "RTT 2026-11-29 12:00".to_string(),
        now.add_ms(-2 * 3_600_000),
        NotesExport::Off,
    );
    older.push_keynotes(vec![Keynote {
        at: now.add_ms(-2 * 3_600_000 + 60_000),
        text: "Older key point".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    older.ended = true;
    save_note(dir.path(), &older, kst()).unwrap();

    // Newer note (30 minutes ago) with keynotes + summary
    let mut newer = NoteRecord::new(
        NoteId("20261129-143600".to_string()),
        "RTT 2026-11-29 14:36".to_string(),
        now.add_ms(-1_800_000),
        NotesExport::Off,
    );
    newer.push_keynotes(vec![
        Keynote {
            at: now.add_ms(-1_500_000),
            text: "Ship v0.10.0".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        },
        Keynote {
            at: now.add_ms(-1_200_000),
            text: "Add Markdown export".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        },
    ]);
    let summary_at = now.add_ms(-900_000);
    newer.push_summary(summary_at, "## Highlights\n- All set.".to_string());
    newer.ended = true;
    save_note(dir.path(), &newer, kst()).unwrap();

    // Seed reviews.json and a corrupt .json file in notes/ to verify both are skipped.
    fs::write(notes_dir(dir.path()).join(REVIEWS_FILE_NAME), "{}").unwrap();
    fs::write(notes_dir(dir.path()).join("corrupt.json"), "{broken").unwrap();

    let json_before = fs::read(note_json_path(dir.path(), &newer.id)).unwrap();
    let md_before = fs::read(note_md_path(dir.path(), &newer.id)).unwrap();

    let view = load_previous_note(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None)
        .expect("previous note found");
    assert_eq!(view.id, Some(newer.id.clone()));
    assert_eq!(view.title, "RTT 2026-11-29 14:36");
    assert_eq!(view.keynotes.len(), 2);
    assert_eq!(view.keynotes[0].text, "Ship v0.10.0");
    assert!(!view.updating);
    assert_eq!(view.review, ReviewState::Idle);
    assert_eq!(
        view.summary,
        SummaryState::Done {
            at: summary_at,
            markdown: "## Highlights\n- All set.".to_string(),
        }
    );

    // Excluding newer falls back to older.
    let fallback = load_previous_note(dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, Some(&newer.id))
        .expect("older note fallback");
    assert_eq!(fallback.id, Some(older.id));
    assert_eq!(fallback.summary, SummaryState::Idle);

    // Disk files untouched.
    assert_eq!(
        fs::read(note_json_path(dir.path(), &newer.id)).unwrap(),
        json_before
    );
    assert_eq!(
        fs::read(note_md_path(dir.path(), &newer.id)).unwrap(),
        md_before
    );
}

#[test]
fn load_previous_note_edge_cases_missing_empty_summary_only_and_7_day_boundary() {
    let now = Timestamp::from_millis(1_795_930_000_000);

    // 1. Missing notes directory -> None.
    let missing = TempDir::new("missing");
    assert!(load_previous_note(missing.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None).is_none());

    // 2. Empty note (no keynotes, no summary) -> None.
    let empty_dir = TempDir::new("empty_note");
    let empty_note = NoteRecord::new(
        NoteId("20261129-140000".to_string()),
        "RTT 2026-11-29 14:00".to_string(),
        now.add_ms(-60_000),
        NotesExport::Off,
    );
    save_note(empty_dir.path(), &empty_note, kst()).unwrap();
    assert!(load_previous_note(empty_dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None).is_none());

    // 3. Summary-only note (no keynotes, non-empty summary) -> Some.
    let summary_dir = TempDir::new("summary_only");
    let mut summary_only = NoteRecord::new(
        NoteId("20261129-141000".to_string()),
        "RTT 2026-11-29 14:10".to_string(),
        now.add_ms(-120_000),
        NotesExport::Off,
    );
    summary_only.push_summary(now.add_ms(-60_000), "## Summary\nDone.".to_string());
    save_note(summary_dir.path(), &summary_only, kst()).unwrap();
    let view = load_previous_note(summary_dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None)
        .expect("summary-only note is valid");
    assert!(view.keynotes.is_empty());
    assert!(matches!(view.summary, SummaryState::Done { .. }));

    // 4. Exact 7-day boundary: age == 7 days included, age == 7 days + 1ms excluded.
    let age_dir = TempDir::new("age_boundary");
    let exact_7d_at = Timestamp::from_millis(now.as_millis() - PREVIOUS_NOTE_MAX_AGE_MS);
    let mut boundary_note = NoteRecord::new(
        NoteId("20261122-140000".to_string()),
        "RTT 2026-11-22 14:00".to_string(),
        exact_7d_at.add_ms(-60_000),
        NotesExport::Off,
    );
    boundary_note.push_keynotes(vec![Keynote {
        at: exact_7d_at,
        text: "Exactly seven days ago".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    }]);
    save_note(age_dir.path(), &boundary_note, kst()).unwrap();

    assert!(load_previous_note(age_dir.path(), now, PREVIOUS_NOTE_MAX_AGE_MS, None).is_some());
    assert!(load_previous_note(
        age_dir.path(),
        now.add_ms(1),
        PREVIOUS_NOTE_MAX_AGE_MS,
        None
    )
    .is_none());
}

//! Engine tests for `LoadOlderHistory`, `PreviousNote`, and `SaveLive`
//! (`docs/keep-plan.md` sections 3.2 and 6).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{
    CaptionEvent, Config, FixedAvailability, FixedLanguages, Keynote, LanguageSettings, NoteId,
    NotesExport, NotesSettings, NullNoteSink, NullNoteTaker, Phase, SaveOutcome, SaveRange,
    SentenceId, SentenceUpdate, SharedNotesSettings, Speaker, StopToken, SummaryState, Timestamp,
    UiCommand,
};
use rtt_notes::{save_note, NoteRecord};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, MAX_OLDER_HISTORY_LIMIT,
};
use rtt_store::{parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-keep-{prefix}-{}-{seq}",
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
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}+09:00");
    parse_rfc3339_timestamp(&raw).expect("valid RFC 3339 timestamp")
}

fn build_deps(
    config: Config,
    store: Option<DataStore>,
    clock: ManualClock,
    ui: Arc<RecordingUiSink>,
    notes_enabled: bool,
    history_load_limit: usize,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: Arc::new(NullNoteTaker),
        note_sink: Arc::new(NullNoteSink),
        notes: SharedNotesSettings::new(NotesSettings {
            enabled: notes_enabled,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    }
}

#[test]
fn load_older_history_runs_on_io_worker_clamps_to_500_and_respects_history_disabled() {
    let dir = TempDir::new("older_worker");
    let store = DataStore::with_offset(dir.path(), "seed", kst());

    // Seed 520 entries spanning 2 days (2026-11-28 and 2026-11-29).
    let day1_base = ts_kst(2026, 11, 28, 10, 0, 0, 0);
    for i in 0..260u64 {
        store
            .append_history(
                SentenceId(i + 1),
                day1_base.add_ms((i as i64) * 1_000),
                format!("D1-{i}"),
                format!("번역1-{i}"),
                "m",
            )
            .unwrap();
    }
    let day2_base = ts_kst(2026, 11, 29, 10, 0, 0, 0);
    for i in 0..260u64 {
        store
            .append_history(
                SentenceId(1000 + i),
                day2_base.add_ms((i as i64) * 1_000),
                format!("D2-{i}"),
                format!("번역2-{i}"),
                "m",
            )
            .unwrap();
    }

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        Some(store.clone()),
        ManualClock::new(now),
        Arc::clone(&ui),
        false,
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Request 1000 entries -> offloaded to IO lane (not executed inline) and clamped to 500.
    let before_all = now;
    driver.send_command(UiCommand::LoadOlderHistory {
        before: before_all,
        limit: 1_000,
    });
    assert_eq!(spawner.pending_io_count(), 1);
    assert!(ui.history_older_updates().is_empty());

    assert!(spawner.run_next_io());
    driver.drain_inbox();

    let updates = ui.history_older_updates();
    assert_eq!(updates.len(), 1);
    let (entries1, reached1) = &updates[0];
    assert_eq!(entries1.len(), MAX_OLDER_HISTORY_LIMIT);
    assert!(!reached1);
    assert_eq!(entries1.first().unwrap().source, "D1-20");
    assert_eq!(entries1.last().unwrap().source, "D2-259");

    // Second page from entries1[0].at gets remaining 20 entries and sets reached_start=true.
    let cursor = entries1[0].at;
    driver.send_command(UiCommand::LoadOlderHistory {
        before: cursor,
        limit: 300,
    });
    assert!(spawner.run_next_io());
    driver.drain_inbox();

    let updates = ui.history_older_updates();
    assert_eq!(updates.len(), 2);
    let (entries2, reached2) = &updates[1];
    assert_eq!(entries2.len(), 20);
    assert!(*reached2);
    assert_eq!(entries2.first().unwrap().source, "D1-0");
    assert_eq!(entries2.last().unwrap().source, "D1-19");

    // When history_enabled = false, emits empty + reached_start=true immediately without IO work.
    let ui_off = Arc::new(RecordingUiSink::new());
    let spawner_off = Arc::new(ManualSpawner::new());
    let deps_off = build_deps(
        Config {
            history_enabled: false,
            ..Config::default()
        },
        Some(store),
        ManualClock::new(now),
        Arc::clone(&ui_off),
        false,
        0,
    );
    let mut driver_off = PipelineDriver::new(deps_off, Arc::clone(&spawner_off));
    driver_off.send_command(UiCommand::LoadOlderHistory {
        before: now,
        limit: 300,
    });
    assert_eq!(spawner_off.pending_io_count(), 0);
    assert_eq!(ui_off.history_older_updates(), vec![(Vec::new(), true)]);
}

#[test]
fn load_older_history_k1_strictly_applies_at_lt_before_with_current_run_entries_on_same_day() {
    let dir = TempDir::new("k1_same_day");
    let prior_store = DataStore::with_offset(dir.path(), "prior-run", kst());
    let t_prior_1 = ts_kst(2026, 11, 29, 10, 0, 0, 0);
    let t_prior_2 = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    prior_store
        .append_history(SentenceId(1), t_prior_1, "Prior line 1", "이전1", "m")
        .unwrap();
    prior_store
        .append_history(SentenceId(2), t_prior_2, "Prior line 2", "이전2", "m")
        .unwrap();

    // Start a fresh run on the same day with history_load_limit = 0 (L-1 / K-1) and emit a
    // live sentence sharing SentenceId(1) in today's JSONL file.
    let t_live = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let clock = ManualClock::new(t_live);
    let current_store = DataStore::with_offset(dir.path(), "current-run", kst());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            partial_translation: false,
            history_enabled: true,
            ..Config::default()
        },
        Some(current_store),
        clock.clone(),
        Arc::clone(&ui),
        false,
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Current run line 1".to_string(),
        phase: Phase::Closed,
        at: t_live,
    }));

    // Case 1: TUI passes before = first live sentence timestamp -> excludes current run line,
    // returns strictly prior entries.
    driver.send_command(UiCommand::LoadOlderHistory {
        before: t_live,
        limit: 300,
    });
    let updates = ui.history_older_updates();
    assert_eq!(updates.len(), 1);
    let sources_at_live: Vec<&str> = updates[0].0.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(sources_at_live, vec!["Prior line 1", "Prior line 2"]);
    assert!(updates[0].1);

    // Case 2: before = now (after t_live) -> includes every entry with at < before, including
    // the already-persisted current run line without colliding with prior SentenceId(1).
    let t_later = ts_kst(2026, 11, 29, 15, 0, 5, 0);
    clock.set(t_later);
    driver.send_command(UiCommand::LoadOlderHistory {
        before: t_later,
        limit: 300,
    });
    let updates = ui.history_older_updates();
    assert_eq!(updates.len(), 2);
    let sources_at_later: Vec<&str> = updates[1].0.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(
        sources_at_later,
        vec!["Prior line 1", "Prior line 2", "Current run line 1"]
    );
    assert!(updates[1].1);
}

#[test]
fn previous_note_startup_present_absent_empty_expired_and_notes_disabled() {
    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    // 1. Present (valid note within 7 days, notes enabled) -> emitted once.
    {
        let dir = TempDir::new("prev_present");
        let mut note = NoteRecord::new(
            NoteId("20261129-143600".to_string()),
            "RTT 2026-11-29 14:36".to_string(),
            ts_kst(2026, 11, 29, 14, 36, 0, 0),
            NotesExport::Off,
        );
        note.push_keynotes(vec![Keynote {
            at: ts_kst(2026, 11, 29, 14, 40, 0, 0),
            text: "Key point 1".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }]);
        note.push_summary(
            ts_kst(2026, 11, 29, 14, 45, 0, 0),
            "## Summary\nReady.".to_string(),
        );
        save_note(dir.path(), &note, kst()).unwrap();

        let ui = Arc::new(RecordingUiSink::new());
        let deps = build_deps(
            Config::default(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            ManualClock::new(now),
            Arc::clone(&ui),
            true,
            0,
        );
        let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        let prev = ui.previous_notes();
        assert_eq!(prev.len(), 1);
        assert_eq!(prev[0].id, Some(note.id));
        assert_eq!(prev[0].keynotes.len(), 1);
        assert!(matches!(prev[0].summary, SummaryState::Done { .. }));
    }

    // 2. Absent (no notes on disk) -> none emitted.
    {
        let dir = TempDir::new("prev_absent");
        let ui = Arc::new(RecordingUiSink::new());
        let deps = build_deps(
            Config::default(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            ManualClock::new(now),
            Arc::clone(&ui),
            true,
            0,
        );
        let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert!(ui.previous_notes().is_empty());
    }

    // 3. Empty (note with no keynotes and no summary) -> none emitted.
    {
        let dir = TempDir::new("prev_empty");
        let note = NoteRecord::new(
            NoteId("20261129-143600".to_string()),
            "RTT 2026-11-29 14:36".to_string(),
            ts_kst(2026, 11, 29, 14, 36, 0, 0),
            NotesExport::Off,
        );
        save_note(dir.path(), &note, kst()).unwrap();

        let ui = Arc::new(RecordingUiSink::new());
        let deps = build_deps(
            Config::default(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            ManualClock::new(now),
            Arc::clone(&ui),
            true,
            0,
        );
        let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert!(ui.previous_notes().is_empty());
    }

    // 4. Older than 7 days -> none emitted.
    {
        let dir = TempDir::new("prev_expired");
        let old_at = ts_kst(2026, 11, 21, 14, 0, 0, 0); // 8 days earlier
        let mut note = NoteRecord::new(
            NoteId("20261121-140000".to_string()),
            "RTT 2026-11-21 14:00".to_string(),
            old_at,
            NotesExport::Off,
        );
        note.push_keynotes(vec![Keynote {
            at: old_at,
            text: "Too old".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }]);
        save_note(dir.path(), &note, kst()).unwrap();

        let ui = Arc::new(RecordingUiSink::new());
        let deps = build_deps(
            Config::default(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            ManualClock::new(now),
            Arc::clone(&ui),
            true,
            0,
        );
        let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert!(ui.previous_notes().is_empty());
    }

    // 5. Notes disabled -> none emitted even when fresh valid note exists.
    {
        let dir = TempDir::new("prev_disabled");
        let mut note = NoteRecord::new(
            NoteId("20261129-143600".to_string()),
            "RTT 2026-11-29 14:36".to_string(),
            ts_kst(2026, 11, 29, 14, 36, 0, 0),
            NotesExport::Off,
        );
        note.push_keynotes(vec![Keynote {
            at: ts_kst(2026, 11, 29, 14, 40, 0, 0),
            text: "Hidden when notes off".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }]);
        save_note(dir.path(), &note, kst()).unwrap();

        let ui = Arc::new(RecordingUiSink::new());
        let deps = build_deps(
            Config::default(),
            Some(DataStore::with_offset(dir.path(), "run", kst())),
            ManualClock::new(now),
            Arc::clone(&ui),
            false,
            0,
        );
        let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        assert!(ui.previous_notes().is_empty());
    }
}

#[test]
fn save_live_covers_all_six_ranges_boundaries_empty_and_write_failure() {
    let data_dir = TempDir::new("save_ranges_data");
    let saved_root = TempDir::new("save_ranges_out");
    let store = DataStore::with_offset(data_dir.path(), "hist", kst())
        .with_saved_dir(saved_root.path().join("Saved"));

    // Reference `now` = 2026-11-29 15:00:00.000 +09:00
    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    let rows: &[(u64, Timestamp, &str, &str, Option<Speaker>)] = &[
        (
            1,
            ts_kst(2026, 11, 28, 23, 59, 59, 999),
            "Yesterday tail",
            "어제",
            None,
        ),
        (
            2,
            ts_kst(2026, 11, 29, 0, 0, 0, 0),
            "Today midnight",
            "자정",
            None,
        ),
        (
            3,
            ts_kst(2026, 11, 29, 13, 59, 59, 999),
            "Just outside 60m",
            "60분전밖",
            None,
        ),
        (
            4,
            ts_kst(2026, 11, 29, 14, 0, 0, 0),
            "Exact 60m boundary",
            "60분경계",
            None,
        ),
        (
            5,
            ts_kst(2026, 11, 29, 14, 30, 0, 0),
            "Exact 30m boundary",
            "30분경계",
            None,
        ),
        (
            6,
            ts_kst(2026, 11, 29, 14, 45, 0, 0),
            "After start before clear",
            "시작후",
            None,
        ),
        (
            7,
            ts_kst(2026, 11, 29, 14, 50, 0, 0),
            "Exact 10m boundary",
            "10분경계",
            Some(Speaker::Me),
        ),
        (
            8,
            ts_kst(2026, 11, 29, 14, 56, 0, 0),
            "After clear line",
            "비운뒤",
            Some(Speaker::Them),
        ),
    ];

    for &(id, at, src, tr, spk) in rows {
        store
            .append_history_with_speaker(SentenceId(id), at, src, tr, "m", spk)
            .unwrap();
    }

    // Start engine at 14:40:00 (so started_at = 14:40:00), history_load_limit = 0 to prove
    // SaveLive reads disk history regardless of what is loaded on screen.
    let clock = ManualClock::new(ts_kst(2026, 11, 29, 14, 40, 0, 0));
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = build_deps(
        Config::default(),
        Some(store),
        clock.clone(),
        Arc::clone(&ui),
        false,
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Advance clock to 15:00:00 and test 6 ranges.
    clock.set(now);

    let run_save = |driver: &mut PipelineDriver<ManualSpawner>,
                    spawner: &ManualSpawner,
                    ui: &RecordingUiSink,
                    range: SaveRange|
     -> (usize, String) {
        let before_count = ui.save_results().len();
        driver.send_command(UiCommand::SaveLive { range });
        assert_eq!(spawner.pending_io_count(), 1);
        assert!(spawner.run_next_io());
        driver.drain_inbox();
        let results = ui.save_results();
        assert_eq!(results.len(), before_count + 1);
        match results.last().unwrap() {
            SaveOutcome::Saved { path, lines } => {
                (*lines, fs::read_to_string(path).expect("read saved md"))
            }
            other => panic!("expected Saved for {range:?}, got {other:?}"),
        }
    };

    // Range 1: LastMinutes(10) -> rows 7, 8 (14:50:00..=15:00:00)
    let (n10, md10) = run_save(&mut driver, &spawner, &ui, SaveRange::LastMinutes(10));
    assert_eq!(n10, 2);
    assert!(md10.contains("(Me) Exact 10m boundary"));
    assert!(md10.contains("After clear line"));
    assert!(!md10.contains("After start before clear"));

    // Range 2: LastMinutes(30) -> rows 5, 6, 7, 8 (14:30:00..=15:00:00)
    let (n30, md30) = run_save(&mut driver, &spawner, &ui, SaveRange::LastMinutes(30));
    assert_eq!(n30, 4);
    assert!(md30.contains("Exact 30m boundary"));
    assert!(!md30.contains("Exact 60m boundary"));

    // Range 3: LastMinutes(60) -> rows 4, 5, 6, 7, 8 (14:00:00..=15:00:00)
    let (n60, md60) = run_save(&mut driver, &spawner, &ui, SaveRange::LastMinutes(60));
    assert_eq!(n60, 5);
    assert!(md60.contains("Exact 60m boundary"));
    assert!(!md60.contains("Just outside 60m"));

    // Range 4a: SinceClear before any ClearLive -> since started_at (14:40:00) -> rows 6, 7, 8
    let (n_since_start, md_start) = run_save(&mut driver, &spawner, &ui, SaveRange::SinceClear);
    assert_eq!(n_since_start, 3);
    assert!(md_start.contains("After start before clear"));
    assert!(!md_start.contains("Exact 30m boundary"));

    // Range 4b: ClearLive at 14:55:00 -> SinceClear only saves row 8 (14:56:00).
    clock.set(ts_kst(2026, 11, 29, 14, 55, 0, 0));
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(1),
    });
    clock.set(now);
    let (n_since_clear, md_clear) = run_save(&mut driver, &spawner, &ui, SaveRange::SinceClear);
    assert_eq!(n_since_clear, 1);
    assert!(md_clear.contains("After clear line"));
    assert!(!md_clear.contains("Exact 10m boundary"));

    // Range 5: Today -> rows 2..=8 (7 rows, excludes Yesterday tail at 23:59:59.999)
    let (n_today, md_today) = run_save(&mut driver, &spawner, &ui, SaveRange::Today);
    assert_eq!(n_today, 7);
    assert!(md_today.contains("Today midnight"));
    assert!(!md_today.contains("Yesterday tail"));

    // Range 6: Between { from, to } inclusive both ends -> rows 4, 5
    let (n_between, md_between) = run_save(
        &mut driver,
        &spawner,
        &ui,
        SaveRange::Between {
            from: ts_kst(2026, 11, 29, 14, 0, 0, 0),
            to: ts_kst(2026, 11, 29, 14, 30, 0, 0),
        },
    );
    assert_eq!(n_between, 2);
    assert!(md_between.contains("Exact 60m boundary"));
    assert!(md_between.contains("Exact 30m boundary"));
    assert!(!md_between.contains("Just outside 60m"));
    assert!(!md_between.contains("After start before clear"));

    // Empty range -> SaveOutcome::Empty
    driver.send_command(UiCommand::SaveLive {
        range: SaveRange::Between {
            from: ts_kst(2026, 11, 20, 0, 0, 0, 0),
            to: ts_kst(2026, 11, 20, 1, 0, 0, 0),
        },
    });
    assert!(spawner.run_next_io());
    driver.drain_inbox();
    assert_eq!(ui.save_results().last(), Some(&SaveOutcome::Empty));

    // Write failure -> SaveOutcome::Failed
    let blocked_path = saved_root.path().join("blocked_file");
    fs::write(&blocked_path, "cannot create dir here").unwrap();
    let ui_fail = Arc::new(RecordingUiSink::new());
    let deps_fail = build_deps(
        Config::default(),
        Some(DataStore::with_offset(data_dir.path(), "hist", kst())),
        ManualClock::new(now),
        Arc::clone(&ui_fail),
        false,
        0,
    )
    .with_saved_dir(&blocked_path);
    let mut driver_fail = PipelineDriver::new(deps_fail, Arc::new(InlineSpawner));
    driver_fail.send_command(UiCommand::SaveLive {
        range: SaveRange::Today,
    });
    assert!(matches!(
        ui_fail.save_results().last(),
        Some(SaveOutcome::Failed { message }) if !message.is_empty()
    ));
}

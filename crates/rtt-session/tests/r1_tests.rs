//! Regression tests for session-plan section 9 (Revision R1: R1-1, R1-3..R1-11, R1-13..R1-15).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rtt_core::{EntryState, LogEntry, SentenceId, Timestamp, UiUpdate};
use rtt_session::testing::{
    build_minimal_flac_header, write_stub_audio_file, FakeEngineGate, FakePlayer, FakeRecorder,
};
use rtt_session::{
    is_valid_session_id, update_tui_config_key, PartRecord, SessionController,
    SessionControllerConfig, SessionStore, UtcOffset,
};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, EngineGate, Level, PartInfo, PartOrigin,
    PlayerStatus, Recorder, RecorderConfig, SessionBackend, SessionCommand, SessionId,
    SessionUpdate, TranscriptLine, WorkMode,
};
use rtt_testkit::ManualClock;

static R1_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const BASE_TS_MS: i64 = 1_795_608_000_000;

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = R1_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-r1-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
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

fn entry_upsert(
    id: u64,
    at_ms: i64,
    source: &str,
    translation: Option<&str>,
    state: EntryState,
) -> UiUpdate {
    UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(at_ms),
        source: source.to_string(),
        translation: translation.map(ToOwned::to_owned),
        state,
        speaker: None,
        lang: None,
        speaker_label: None,
    })
}

fn make_controller(
    sessions_dir: &Path,
    data_dir: Option<&Path>,
    recorder: FakeRecorder,
    player: FakePlayer,
    gate: FakeEngineGate,
    clock: ManualClock,
) -> SessionController {
    let mut cfg = SessionControllerConfig::new(sessions_dir);
    cfg.data_dir = data_dir.map(Path::to_path_buf);
    cfg.utc_offset = kst();
    SessionController::new(
        cfg,
        Box::new(recorder),
        Box::new(player),
        Arc::new(gate),
        Arc::new(clock),
    )
}

// ----------------------------------------------------------------------------
// Global log capturer used by r1_15 S-10 test.
// ----------------------------------------------------------------------------
struct CapturingLogger {
    messages: Mutex<Vec<String>>,
}

impl log::Log for CapturingLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let line = format!("[{}] {}", record.level(), record.args());
        self.messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line);
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<CapturingLogger> = OnceLock::new();

fn captured_logs_handle() -> &'static CapturingLogger {
    let logger = LOGGER.get_or_init(|| CapturingLogger {
        messages: Mutex::new(Vec::new()),
    });
    let _ = log::set_logger(logger);
    log::set_max_level(log::LevelFilter::Trace);
    logger
}

// ============================================================================
// R1-1: Session-unique transcript line numbers across restarts & continues
// ============================================================================

#[test]
fn r1_1_session_unique_line_numbers_across_restart_and_continue() {
    let dir = TempDir::new("r1_1");
    let sessions_dir = dir.path().join("sessions");

    // App run 1: record 3 sentences with engine IDs 1, 2, 3.
    let sid = {
        let rec = FakeRecorder::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);
        let mut ctrl = make_controller(
            &sessions_dir,
            None,
            rec.clone(),
            FakePlayer::new(),
            FakeEngineGate::new(),
            clock,
        );
        ctrl.handle(SessionCommand::ToggleRecording);
        let sid = ctrl.active_session().unwrap().clone();
        for (idx, text) in [(1, "One"), (2, "Two"), (3, "Three")] {
            rec.set_elapsed_ms(idx * 2_000);
            ctrl.on_ui_update(&entry_upsert(
                idx,
                BASE_TS_MS + (idx as i64) * 2_000,
                text,
                None,
                EntryState::Done,
            ));
        }
        rec.set_elapsed_ms(8_000);
        ctrl.handle(SessionCommand::ToggleRecording);
        sid
    };

    // App run 2 (brand new SessionController): engine IDs restart at 1 and 2!
    let rec2 = FakeRecorder::new();
    let clock2 = ManualClock::from_millis(BASE_TS_MS + 20_000);
    let mut ctrl2 = make_controller(
        &sessions_dir,
        None,
        rec2.clone(),
        FakePlayer::new(),
        FakeEngineGate::new(),
        clock2,
    );
    ctrl2.handle(SessionCommand::ContinueSession(sid.clone()));

    rec2.set_elapsed_ms(2_000);
    let u4 = ctrl2.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 22_000,
        "Four after restart",
        None,
        EntryState::Done,
    ));
    rec2.set_elapsed_ms(4_000);
    let u5 = ctrl2.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 24_000,
        "Five after restart",
        None,
        EntryState::Done,
    ));
    rec2.set_elapsed_ms(5_000);
    ctrl2.handle(SessionCommand::ToggleRecording);

    // Assigned session-unique line numbers must be 4 and 5 (not 1 and 2!).
    assert!(matches!(
        &u4[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 4
    ));
    assert!(matches!(
        &u5[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 5
    ));

    // All 5 lines must survive deduplication in transcript.jsonl.
    let loaded = ctrl2.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(loaded.len(), 5);
    let nums: Vec<u64> = loaded.iter().map(|l| l.sentence).collect();
    assert_eq!(nums, vec![1, 2, 3, 4, 5]);
    assert_eq!(loaded[0].source, "One");
    assert_eq!(loaded[3].source, "Four after restart");
    assert_eq!(loaded[4].source, "Five after restart");

    // Stopping cleared the engine ID map: part 3 continues with line 6 (engine IDs keep
    // rising within one app run).
    ctrl2.handle(SessionCommand::ContinueSession(sid.clone()));
    rec2.set_elapsed_ms(2_000);
    let u6 = ctrl2.on_ui_update(&entry_upsert(
        3,
        BASE_TS_MS + 30_000,
        "Six in part 3",
        None,
        EntryState::Done,
    ));
    assert!(matches!(
        &u6[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 6
    ));
    ctrl2.handle(SessionCommand::ToggleRecording);
}

// ============================================================================
// R1-3: wants_tick() loop drives multi-part advance, finish, and player failure
// ============================================================================

#[test]
fn r1_3_wants_tick_loop_drives_multipart_advance_finish_and_player_failure() {
    let dir = TempDir::new("r1_3");
    let sessions_dir = dir.path().join("sessions");
    let rec = FakeRecorder::new();
    let player = FakePlayer::new();
    let gate = FakeEngineGate::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        rec.clone(),
        player.clone(),
        gate,
        clock.clone(),
    );

    // Record 2 parts: 10s + 8s.
    ctrl.handle(SessionCommand::ToggleRecording);
    let sid = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(10_000);
    ctrl.handle(SessionCommand::ToggleRecording);
    ctrl.handle(SessionCommand::ToggleRecording);
    rec.set_elapsed_ms(8_000);
    ctrl.handle(SessionCommand::ToggleRecording);

    // Open & Play.
    ctrl.handle(SessionCommand::OpenSession(sid.clone()));
    assert!(!ctrl.wants_tick());
    ctrl.handle(SessionCommand::PlayPause);
    assert!(ctrl.wants_tick());

    // Simulate part 1 finishing (FakePlayer sets playing=false immediately!).
    player.mark_finished();
    // Strict loop: call tick() ONLY while wants_tick() is true!
    assert!(
        ctrl.wants_tick(),
        "wants_tick must stay true until tick() observes part end"
    );
    let mut switched_to_part_2 = false;
    let mut saw_finished = false;
    let mut iterations = 0;
    while ctrl.wants_tick() && iterations < 10 {
        iterations += 1;
        clock.advance_ms(300);
        let updates = ctrl.tick();
        if player
            .current_path()
            .is_some_and(|p| p.ends_with("part-002.flac"))
            && !switched_to_part_2
        {
            switched_to_part_2 = true;
            // Now finish part 2 as well.
            player.mark_finished();
        }
        if updates.iter().any(|u| {
            matches!(
                u,
                SessionUpdate::Player(PlayerStatus::Open {
                    finished: true,
                    playing: false,
                    position_ms: 18_000,
                    ..
                })
            )
        }) {
            saw_finished = true;
        }
    }
    assert!(switched_to_part_2);
    assert!(saw_finished);
    assert!(!ctrl.wants_tick());

    // Now restart playback and inject an async player failure (which sets player.is_playing()=false).
    ctrl.handle(SessionCommand::PlayPause);
    assert!(ctrl.wants_tick());
    player.inject_failure(AudioError::new(
        AudioErrorKind::Backend,
        "audio output lost",
    ));
    assert!(
        ctrl.wants_tick(),
        "wants_tick must remain true until tick() drains player failure"
    );

    let mut saw_error = false;
    let mut saw_closed = false;
    let mut fail_iters = 0;
    while ctrl.wants_tick() && fail_iters < 5 {
        fail_iters += 1;
        clock.advance_ms(300);
        for u in ctrl.tick() {
            match u {
                SessionUpdate::Error(_) => saw_error = true,
                SessionUpdate::Player(PlayerStatus::Closed) => saw_closed = true,
                _ => {}
            }
        }
    }
    assert!(saw_error);
    assert!(saw_closed);
    assert!(!ctrl.wants_tick());
}

// ============================================================================
// R1-4: Flush pending sentences BEFORE timeline ends on mode switch & close
// ============================================================================

#[test]
fn r1_4_flushes_pending_entries_before_timeline_ends_on_mode_switch_and_close() {
    let dir = TempDir::new("r1_4");
    let sessions_dir = dir.path().join("sessions");
    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        FakeRecorder::new(),
        player.clone(),
        FakeEngineGate::new(),
        clock,
    );

    // Open an external file with no transcript -> live_transcribing = true.
    let ext = dir.path().join("live_flush.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 10_000).unwrap();
    let open_u = ctrl.handle(SessionCommand::OpenFile(ext));
    let sid = open_u
        .iter()
        .find_map(|u| match u {
            SessionUpdate::Player(PlayerStatus::Open { session, .. }) => Some(session.clone()),
            _ => None,
        })
        .unwrap();

    // Send an Open (unfinalized) sentence at pos=3000ms.
    ctrl.handle(SessionCommand::PlayPause);
    player.set_position_ms(3_000);
    assert!(ctrl
        .on_ui_update(&entry_upsert(
            1,
            BASE_TS_MS + 3_000,
            "Pending before RecordOnly",
            None,
            EntryState::Open
        ))
        .is_empty());

    // Switch mode to RecordOnly -> must flush pending sentence BEFORE live_transcribing turns false!
    let mode_u = ctrl.handle(SessionCommand::SetMode(WorkMode::RecordOnly));
    assert!(mode_u.iter().any(|u| matches!(
        u,
        SessionUpdate::TranscriptUpsert(l) if l.source == "Pending before RecordOnly"
    )));

    // Switch back to Translate, add another Open sentence, then ClosePlayer -> must flush before close!
    ctrl.handle(SessionCommand::SetMode(WorkMode::Translate));
    player.set_position_ms(6_000);
    ctrl.on_ui_update(&entry_upsert(
        1, // engine restarted ID 1 -> must get line number 2 (R1-1)
        BASE_TS_MS + 6_000,
        "Pending before ClosePlayer",
        Some("닫기 전 미확정"),
        EntryState::Translating,
    ));
    let close_u = ctrl.handle(SessionCommand::ClosePlayer);
    assert!(close_u.iter().any(|u| matches!(
        u,
        SessionUpdate::TranscriptUpsert(l)
            if l.sentence == 2 && l.source == "Pending before ClosePlayer"
    )));

    let loaded = ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].source, "Pending before RecordOnly");
    assert_eq!(loaded[1].source, "Pending before ClosePlayer");
}

// ============================================================================
// R1-5: Failed open while another session is open emits Closed + Transcript([]) + gate
// ============================================================================

#[test]
fn r1_5_failed_open_while_session_open_emits_closed_empty_transcript_and_restores_gate() {
    let dir = TempDir::new("r1_5");
    let sessions_dir = dir.path().join("sessions");
    let rec = FakeRecorder::new();
    let player = FakePlayer::new();
    let gate = FakeEngineGate::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        rec.clone(),
        player.clone(),
        gate.clone(),
        clock.clone(),
    );

    // Session A with transcript.
    ctrl.handle(SessionCommand::ToggleRecording);
    let sid_a = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(2_000);
    ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 2_000,
        "Session A line",
        Some("세션 A"),
        EntryState::Done,
    ));
    ctrl.handle(SessionCommand::ToggleRecording);

    // Session B.
    ctrl.handle(SessionCommand::NewSession);
    clock.advance_ms(2_000);
    ctrl.handle(SessionCommand::ToggleRecording);
    let sid_b = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(2_000);
    ctrl.handle(SessionCommand::ToggleRecording);

    // Open Session A -> gate.captions becomes false (following transcribed session).
    ctrl.handle(SessionCommand::OpenSession(sid_a));
    assert!(!gate.captions());

    // Fail player.load when switching to Session B.
    player.fail_next_load(AudioError::new(AudioErrorKind::Backend, "decode failed"));
    let updates = ctrl.handle(SessionCommand::OpenSession(sid_b));

    assert!(updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Closed))));
    assert!(updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Transcript(lines) if lines.is_empty())));
    assert!(updates.iter().any(|u| matches!(u, SessionUpdate::Error(_))));
    assert!(
        gate.captions(),
        "gate.captions must be restored after previous session closed"
    );
}

// ============================================================================
// R1-6: transcript.txt regenerated on stop, close, shutdown, and startup recovery
// ============================================================================

#[test]
fn r1_6_transcript_txt_regenerated_on_stop_close_shutdown_and_startup_recovery() {
    let dir = TempDir::new("r1_6");
    let sessions_dir = dir.path().join("sessions");
    let rec = FakeRecorder::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        rec.clone(),
        FakePlayer::new(),
        FakeEngineGate::new(),
        clock.clone(),
    );

    ctrl.handle(SessionCommand::ToggleRecording);
    let sid = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(3_000);
    ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Regenerate me",
        Some("다시 생성"),
        EntryState::Done,
    ));
    ctrl.handle(SessionCommand::ToggleRecording);

    let txt_path = sessions_dir.join(&sid.0).join("transcript.txt");
    assert!(txt_path.is_file());

    // 1. Delete transcript.txt -> startup recovery creates it automatically.
    fs::remove_file(&txt_path).unwrap();
    let mut ctrl2 = make_controller(
        &sessions_dir,
        None,
        FakeRecorder::new(),
        FakePlayer::new(),
        FakeEngineGate::new(),
        clock.clone(),
    );
    assert!(txt_path.is_file());
    assert!(fs::read_to_string(&txt_path)
        .unwrap()
        .contains("Regenerate me"));

    // 2. Delete transcript.txt -> OpenSession + ClosePlayer (not dirty) recreates it.
    fs::remove_file(&txt_path).unwrap();
    ctrl2.handle(SessionCommand::OpenSession(sid.clone()));
    ctrl2.handle(SessionCommand::ClosePlayer);
    assert!(txt_path.is_file());

    // 3. Delete transcript.txt -> OpenSession + shutdown() recreates it.
    fs::remove_file(&txt_path).unwrap();
    ctrl2.handle(SessionCommand::OpenSession(sid));
    ctrl2.shutdown();
    assert!(txt_path.is_file());
}

// ============================================================================
// R1-7: Unknown-duration FLAC (total_samples=0) followed by Part 2
// ============================================================================

#[test]
fn r1_7_unknown_duration_flac_part_followed_by_part_2_keeps_monotonic_position_and_persists_durations(
) {
    let dir = TempDir::new("r1_7");
    let sessions_dir = dir.path().join("sessions");
    let store = SessionStore::new(&sessions_dir, kst());

    let mut manifest = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), Some("Zero-Header FLAC"))
        .unwrap();
    let sdir = store.session_dir(&manifest.id);

    // Part 1: FLAC header with total_samples = 0 (duration_ms = 0).
    let p1_path = sdir.join("part-001.flac");
    fs::write(&p1_path, build_minimal_flac_header(48_000, 1, 0)).unwrap();
    // Part 2: FLAC header with duration = 10_000 ms, but manifest initially has duration_ms = 0!
    let p2_path = sdir.join("part-002.flac");
    fs::write(&p2_path, build_minimal_flac_header(48_000, 1, 10_000)).unwrap();

    manifest.parts.push(PartRecord {
        index: 1,
        file: "part-001.flac".to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Flac),
        sample_rate: 48_000,
        channels: 1,
        duration_ms: 0,
        started_at: Timestamp::from_millis(BASE_TS_MS),
        complete: true,
        mic: None,
    });
    manifest.parts.push(PartRecord {
        index: 2,
        file: "part-002.flac".to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Flac),
        sample_rate: 48_000,
        channels: 1,
        duration_ms: 0,
        started_at: Timestamp::from_millis(BASE_TS_MS + 10_000),
        complete: true,
        mic: None,
    });
    store.save_manifest(&manifest).unwrap();

    // Add 1 line in Part 1 (offset 3_000) and 1 line in Part 2 (offset 2_000).
    store
        .append_transcript_line(
            &manifest.id,
            &TranscriptLine {
                sentence: 1,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 3_000,
                },
                end_ms: Some(4_000),
                at: Timestamp::from_millis(BASE_TS_MS + 3_000),
                source: "Line in part 1".to_string(),
                translation: None,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
        )
        .unwrap();
    store
        .append_transcript_line(
            &manifest.id,
            &TranscriptLine {
                sentence: 2,
                pos: AudioPos {
                    part: 2,
                    offset_ms: 2_000,
                },
                end_ms: Some(3_000),
                at: Timestamp::from_millis(BASE_TS_MS + 12_000),
                source: "Line in part 2".to_string(),
                translation: None,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
        )
        .unwrap();

    let player = FakePlayer::new();
    // Part 1 returns MediaInfo { duration_ms: None } (total_samples=0 FLAC).
    player.set_file_duration(&p1_path, None);
    // Part 2 returns MediaInfo { duration_ms: Some(10_000) } from its FLAC header.

    let clock = ManualClock::from_millis(BASE_TS_MS + 20_000);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        FakeRecorder::new(),
        player.clone(),
        FakeEngineGate::new(),
        clock.clone(),
    );

    ctrl.handle(SessionCommand::OpenSession(manifest.id.clone()));
    ctrl.handle(SessionCommand::PlayPause);

    // Advance Part 1 to 4_000 ms -> position = 4_000, current_line = Some(0).
    player.set_position_ms(4_000);
    clock.advance_ms(300);
    let u1 = ctrl.tick();
    assert!(u1.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 4_000,
            current_line: Some(0),
            ..
        })
    )));

    // Part 1 reaches 7_000 ms and finishes!
    player.set_position_ms(7_000);
    player.mark_finished();
    clock.advance_ms(300);
    let u2 = ctrl.tick();

    // Must record Part 1 duration=7_000, load Part 2 (filling Part 2 duration=10_000), and NOT move backwards!
    assert!(u2.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 7_000,
            duration_ms: Some(17_000),
            playing: true,
            finished: false,
            ..
        })
    )));

    // Advance Part 2 by 2_500 ms -> cumulative 9_500 ms >= (7_000 + 2_000) -> current_line = Some(1).
    player.set_position_ms(2_500);
    clock.advance_ms(300);
    let u3 = ctrl.tick();
    assert!(u3.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 9_500,
            current_line: Some(1),
            ..
        })
    )));

    // Finish Part 2 -> cumulative 17_000 ms.
    player.mark_finished();
    clock.advance_ms(300);
    let u4 = ctrl.tick();
    assert!(u4.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 17_000,
            finished: true,
            ..
        })
    )));

    // Verify both part durations were persisted to session.json.
    let saved = store.load_manifest(&manifest.id).unwrap();
    assert_eq!(saved.parts[0].duration_ms, 7_000);
    assert_eq!(saved.parts[1].duration_ms, 10_000);
}

// ============================================================================
// R1-8: jsonl reads byte lines and skips invalid UTF-8 lines individually
// ============================================================================

#[test]
fn r1_8_jsonl_skips_invalid_utf8_byte_line_and_reads_valid_lines() {
    let dir = TempDir::new("r1_8");
    let store = SessionStore::new(dir.path(), kst());
    let manifest = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), None)
        .unwrap();

    let l1 = TranscriptLine {
        sentence: 1,
        pos: AudioPos {
            part: 1,
            offset_ms: 1_000,
        },
        end_ms: Some(2_000),
        at: Timestamp::from_millis(BASE_TS_MS + 1_000),
        source: "Before bad utf8".to_string(),
        translation: None,
        speaker: None,
        lang: None,
        speaker_label: None,
    };
    let l2 = TranscriptLine {
        sentence: 2,
        pos: AudioPos {
            part: 1,
            offset_ms: 3_000,
        },
        end_ms: Some(4_000),
        at: Timestamp::from_millis(BASE_TS_MS + 3_000),
        source: "After bad utf8".to_string(),
        translation: Some("손상 뒤 정상 줄".to_string()),
        speaker: None,
        lang: None,
        speaker_label: None,
    };

    let mut raw = Vec::new();
    raw.extend_from_slice(serde_json::to_string(&l1).unwrap().as_bytes());
    raw.push(b'\n');
    raw.extend_from_slice(b"\xff\xfe\x80not-valid-utf8\n");
    raw.extend_from_slice(serde_json::to_string(&l2).unwrap().as_bytes());
    raw.push(b'\n');

    fs::write(
        store.session_dir(&manifest.id).join("transcript.jsonl"),
        &raw,
    )
    .unwrap();

    let loaded = store.load_transcript(&manifest.id).unwrap();
    assert_eq!(loaded.skipped_lines, 1);
    assert_eq!(loaded.lines.len(), 2);
    assert_eq!(loaded.lines[0].source, "Before bad utf8");
    assert_eq!(loaded.lines[1].source, "After bad utf8");
}

// ============================================================================
// R1-9: Folder name is authoritative session ID & path traversal is rejected
// ============================================================================

#[test]
fn r1_9_folder_name_overrides_manifest_id_and_rejects_path_traversal() {
    let dir = TempDir::new("r1_9");
    let sessions_dir = dir.path().join("sessions");
    let store = SessionStore::new(&sessions_dir, kst());

    // Create a valid folder, then tamper with session.json's `id` field to point outside.
    let folder_id = SessionId("20261125-210000".to_string());
    let folder = sessions_dir.join(&folder_id.0);
    fs::create_dir_all(&folder).unwrap();
    let tampered = format!(
        r#"{{
            "version": 1,
            "id": "../escaped-outside",
            "name": "Tampered",
            "created_at": {BASE_TS_MS},
            "updated_at": {BASE_TS_MS},
            "parts": []
        }}"#
    );
    fs::write(folder.join("session.json"), tampered).unwrap();

    // Scan and load_manifest must both enforce folder_id, never `../escaped-outside`.
    let scan = store.scan_sessions(false);
    assert_eq!(scan.summaries.len(), 1);
    assert_eq!(scan.summaries[0].id, folder_id);

    let loaded = store.load_manifest(&folder_id).unwrap();
    assert_eq!(loaded.id, folder_id);
    assert!(!dir.path().join("escaped-outside").exists());

    // Direct invalid session ID validation.
    for bad in ["", ".", "..", ".trash", "../evil", "a/b", r"a\b", "C:drive"] {
        assert!(!is_valid_session_id(bad), "expected invalid id: {bad:?}");
        assert!(store.load_manifest(&SessionId(bad.to_string())).is_err());
        assert!(store
            .trash_session(
                &SessionId(bad.to_string()),
                Timestamp::from_millis(BASE_TS_MS)
            )
            .is_err());
    }

    // Controller rejects traversal IDs cleanly without touching outside directories.
    let victim = dir.path().join("victim");
    fs::create_dir_all(&victim).unwrap();
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        FakeRecorder::new(),
        FakePlayer::new(),
        FakeEngineGate::new(),
        ManualClock::from_millis(BASE_TS_MS),
    );
    let trash_u = ctrl.handle(SessionCommand::Trash(SessionId("../victim".to_string())));
    assert!(trash_u.iter().any(|u| matches!(u, SessionUpdate::Error(_))));
    assert!(
        victim.is_dir(),
        "outside victim folder must never be touched"
    );
}

// ============================================================================
// R1-10: tui.json single-key update preserves unknown keys & never overwrites corrupt
// ============================================================================

#[test]
fn r1_10_tui_json_update_preserves_unknown_keys_and_never_overwrites_corrupt() {
    let dir = TempDir::new("r1_10");
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let tui_path = data_dir.join("tui.json");

    // 1. Existing valid tui.json with unknown keys.
    fs::write(
        &tui_path,
        r#"{"record_channels": 2, "custom_unknown": {"keep": true, "n": 42}}"#,
    )
    .unwrap();

    let updated = update_tui_config_key(
        &data_dir,
        "last_open_dir",
        serde_json::Value::String("D:/audio".to_string()),
    )
    .unwrap();
    assert!(updated);

    let after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&tui_path).unwrap()).unwrap();
    assert_eq!(after["record_channels"], 2);
    assert_eq!(after["custom_unknown"]["keep"], true);
    assert_eq!(after["custom_unknown"]["n"], 42);
    assert_eq!(after["last_open_dir"], "D:/audio");

    // 2. Corrupt tui.json must NOT be overwritten.
    let corrupt_text = "{corrupt json do not touch";
    fs::write(&tui_path, corrupt_text).unwrap();
    let updated_corrupt = update_tui_config_key(
        &data_dir,
        "last_open_dir",
        serde_json::Value::String("D:/other".to_string()),
    )
    .unwrap();
    assert!(!updated_corrupt);
    assert_eq!(fs::read_to_string(&tui_path).unwrap(), corrupt_text);
}

// ============================================================================
// R1-11: Start writes complete:false manifest BEFORE recorder.start, respects disk
//        part-NNN.* numbers, never overwrites, and rolls back if no file created
// ============================================================================

struct InspectingRecorder {
    saw_incomplete_manifest_on_start: Arc<AtomicBool>,
    fail_start: Arc<AtomicBool>,
    recording: bool,
}

impl Recorder for InspectingRecorder {
    fn start(&mut self, out_path: &Path, _cfg: &RecorderConfig) -> Result<(), AudioError> {
        // Verify session.json ALREADY contains this part with complete: false BEFORE start finishes!
        let manifest_path = out_path.parent().unwrap().join("session.json");
        let raw = fs::read_to_string(manifest_path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let file_name = out_path.file_name().unwrap().to_str().unwrap();
        let found = json["parts"].as_array().unwrap().iter().any(|p| {
            p["file"].as_str() == Some(file_name) && p["complete"].as_bool() == Some(false)
        });
        self.saw_incomplete_manifest_on_start
            .store(found, Ordering::SeqCst);

        if self.fail_start.load(Ordering::SeqCst) {
            return Err(AudioError::new(AudioErrorKind::NoDevice, "no device"));
        }
        write_stub_audio_file(out_path, AudioCodec::Flac, 48_000, 1, 1_000).unwrap();
        self.recording = true;
        Ok(())
    }

    fn is_recording(&self) -> bool {
        self.recording
    }

    fn elapsed_ms(&self) -> u64 {
        1_000
    }

    fn level(&self) -> Level {
        Level::default()
    }

    fn stop(&mut self) -> Result<PartInfo, AudioError> {
        self.recording = false;
        Ok(PartInfo {
            codec: AudioCodec::Flac,
            sample_rate: 48_000,
            channels: 1,
            duration_ms: 1_000,
            bytes: 42,
        })
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        None
    }
}

#[test]
fn r1_11_start_writes_incomplete_manifest_first_respects_disk_part_numbers_and_rolls_back() {
    let dir = TempDir::new("r1_11");
    let sessions_dir = dir.path().join("sessions");

    let saw_incomplete = Arc::new(AtomicBool::new(false));
    let fail_start = Arc::new(AtomicBool::new(true));

    let mut cfg = SessionControllerConfig::new(&sessions_dir);
    cfg.utc_offset = kst();
    let mut ctrl = SessionController::new(
        cfg,
        Box::new(InspectingRecorder {
            saw_incomplete_manifest_on_start: saw_incomplete.clone(),
            fail_start: fail_start.clone(),
            recording: false,
        }),
        Box::new(FakePlayer::new()),
        Arc::new(FakeEngineGate::new()),
        Arc::new(ManualClock::from_millis(BASE_TS_MS)),
    );

    // 1. Start fails without creating audio file -> manifest HAD complete:false during start,
    //    then rolled back so manifest.parts is empty afterwards!
    ctrl.handle(SessionCommand::ToggleRecording);
    assert!(saw_incomplete.load(Ordering::SeqCst));
    let sid = ctrl.active_session().unwrap().clone();
    assert!(ctrl.store().load_manifest(&sid).unwrap().parts.is_empty());

    // 2. Plant an untracked `part-003.flac` on disk -> next start MUST pick `part-004.flac`
    //    and never overwrite `part-003.flac`.
    let orphan_path = sessions_dir.join(&sid.0).join("part-003.flac");
    fs::write(&orphan_path, b"do not overwrite").unwrap();

    fail_start.store(false, Ordering::SeqCst);
    saw_incomplete.store(false, Ordering::SeqCst);
    ctrl.handle(SessionCommand::ToggleRecording);
    assert!(saw_incomplete.load(Ordering::SeqCst));
    ctrl.handle(SessionCommand::ToggleRecording);

    assert_eq!(fs::read(&orphan_path).unwrap(), b"do not overwrite");
    let m = ctrl.store().load_manifest(&sid).unwrap();
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.parts[0].index, 4);
    assert_eq!(m.parts[0].file, "part-004.flac");
    assert!(sessions_dir.join(&sid.0).join("part-004.flac").is_file());
}

// ============================================================================
// R1-13: Failed start reuses empty 0-part session without accumulating folders
// ============================================================================

#[test]
fn r1_13_failed_start_reuses_empty_session_without_accumulating_folders() {
    let dir = TempDir::new("r1_13");
    let sessions_dir = dir.path().join("sessions");
    let rec = FakeRecorder::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        rec.clone(),
        FakePlayer::new(),
        FakeEngineGate::new(),
        clock.clone(),
    );

    // Fail twice -> still only ONE 0-part session folder created and reused!
    rec.fail_next_start(AudioError::new(AudioErrorKind::NoDevice, "no device 1"));
    ctrl.handle(SessionCommand::ToggleRecording);
    let sid = ctrl.active_session().unwrap().clone();

    clock.advance_ms(2_000);
    rec.fail_next_start(AudioError::new(AudioErrorKind::NoDevice, "no device 2"));
    ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(ctrl.active_session(), Some(&sid));

    // Third attempt succeeds -> reuses that exact session folder!
    clock.advance_ms(2_000);
    ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(ctrl.active_session(), Some(&sid));
    rec.set_elapsed_ms(2_000);
    ctrl.handle(SessionCommand::ToggleRecording);

    let folders: Vec<_> = fs::read_dir(&sessions_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    assert_eq!(folders.len(), 1);
    assert_eq!(ctrl.store().load_manifest(&sid).unwrap().parts.len(), 1);
}

// ============================================================================
// R1-14: Dead recorder single error, single corrupt notice per run, seek error
//        re-emits Player, Flac->Wav fallback Notice once
// ============================================================================

#[test]
fn r1_14_dead_recorder_single_error_single_corrupt_notice_seek_error_emits_player_and_flac_fallback_notice_once(
) {
    let dir = TempDir::new("r1_14");
    let sessions_dir = dir.path().join("sessions");

    // Plant one corrupt manifest before startup.
    let bad_dir = sessions_dir.join("20261125-205000");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(bad_dir.join("session.json"), "{corrupt").unwrap();

    let rec = FakeRecorder::new();
    rec.set_unsupported_codec(AudioCodec::Flac);
    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        None,
        rec.clone(),
        player.clone(),
        FakeEngineGate::new(),
        clock.clone(),
    );

    // 1. Corrupt-file notice emitted ONCE across snapshot + snapshot + RefreshList.
    let s1 = ctrl.snapshot();
    assert_eq!(
        s1.iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        1
    );
    let s2 = ctrl.snapshot();
    assert_eq!(
        s2.iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        0
    );
    let r1 = ctrl.handle(SessionCommand::RefreshList);
    assert_eq!(
        r1.iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        0
    );

    // 2. Flac->Wav fallback emits Notice ONCE on first recording, 0 times on second recording.
    let start1 = ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(
        start1
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        1
    );
    let sid = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(2_000);
    ctrl.handle(SessionCommand::ToggleRecording);

    let start2 = ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(
        start2
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        0
    );

    // 3. Recorder dies asynchronously, then user stops BEFORE tick() -> Error emitted ONCE total!
    rec.set_elapsed_ms(3_000);
    rec.inject_failure(AudioError::new(AudioErrorKind::NoDevice, "unplugged"));
    let stop_u = ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(
        stop_u
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Error(_)))
            .count(),
        1
    );
    let tick_after = ctrl.tick();
    assert_eq!(
        tick_after
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Error(_)))
            .count(),
        0
    );

    // 4. Seek failure still re-emits Player status alongside Error.
    ctrl.handle(SessionCommand::OpenSession(sid));
    player.fail_next_seek(AudioError::new(AudioErrorKind::Backend, "seek failed"));
    let seek_u = ctrl.handle(SessionCommand::SeekTo(1_000));
    assert!(seek_u
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Open { .. }))));
    assert!(seek_u.iter().any(|u| matches!(u, SessionUpdate::Error(_))));
}

// ============================================================================
// R1-15: Real log capture (S-10), controller-level repeated Done, shutdown with open player
// ============================================================================

#[test]
fn r1_15_s10_log_capture_repeated_done_same_id_and_shutdown_with_open_player() {
    let logger = captured_logs_handle();
    logger
        .messages
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();

    let dir = TempDir::new("r1_15");
    let secret_user_segment = "SecretUserName777";
    let sessions_dir = dir.path().join(secret_user_segment).join("sessions");
    let data_dir = dir.path().join(secret_user_segment).join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("tui.json"), "{corrupt").unwrap();

    let rec = FakeRecorder::new();
    let player = FakePlayer::new();
    let gate = FakeEngineGate::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        Some(&data_dir),
        rec.clone(),
        player.clone(),
        gate.clone(),
        clock,
    );

    // 1. Controller-level repeated Done for the same engine ID -> appends twice, same sentence #.
    ctrl.handle(SessionCommand::ToggleRecording);
    let sid = ctrl.active_session().unwrap().clone();
    rec.set_elapsed_ms(2_000);
    let d1 = ctrl.on_ui_update(&entry_upsert(
        7,
        BASE_TS_MS + 2_000,
        "TOP_SECRET_CAPTION_DRAFT_999",
        Some("비밀 초안"),
        EntryState::Done,
    ));
    rec.set_elapsed_ms(3_500);
    let d2 = ctrl.on_ui_update(&entry_upsert(
        7,
        BASE_TS_MS + 3_500,
        "TOP_SECRET_CAPTION_FINAL_999",
        Some("비밀 최종"),
        EntryState::Done,
    ));
    assert!(matches!(
        &d1[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 1
    ));
    assert!(matches!(
        &d2[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 1 && l.source == "TOP_SECRET_CAPTION_FINAL_999"
    ));
    ctrl.handle(SessionCommand::ToggleRecording);

    let raw_jsonl = fs::read_to_string(sessions_dir.join(&sid.0).join("transcript.jsonl")).unwrap();
    assert_eq!(raw_jsonl.lines().count(), 2);
    let deduped = ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].source, "TOP_SECRET_CAPTION_FINAL_999");

    // Trigger corrupt transcript + tui.json + recorder failure logging paths.
    fs::OpenOptions::new()
        .append(true)
        .open(sessions_dir.join(&sid.0).join("transcript.jsonl"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"TOP_SECRET_CORRUPT_LINE\n"))
        .unwrap();
    ctrl.handle(SessionCommand::RefreshList);

    // 2. Shutdown while player is open (with an Open pending live_transcribing sentence).
    let ext = dir.path().join(secret_user_segment).join("clip.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 5_000).unwrap();
    let open_u = ctrl.handle(SessionCommand::OpenFile(ext));
    let ext_sid = open_u
        .iter()
        .find_map(|u| match u {
            SessionUpdate::Player(PlayerStatus::Open { session, .. }) => Some(session.clone()),
            _ => None,
        })
        .unwrap();
    player.set_position_ms(2_500);
    ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 10_000,
        "TOP_SECRET_PLAYER_OPEN_999",
        None,
        EntryState::Open,
    ));
    let shut_u = ctrl.shutdown();
    assert!(shut_u
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Closed))));
    assert!(player.current_path().is_none());
    let ext_txt = fs::read_to_string(sessions_dir.join(&ext_sid.0).join("transcript.txt")).unwrap();
    assert!(ext_txt.contains("TOP_SECRET_PLAYER_OPEN_999"));

    // 3. Assert captured logs contain ZERO private caption text and ZERO user-identifying paths.
    let logs = logger
        .messages
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert!(!logs.is_empty(), "expected at least one captured log line");
    for line in &logs {
        assert!(
            !line.contains("TOP_SECRET"),
            "log leaked caption text: {line}"
        );
        assert!(
            !line.contains(secret_user_segment),
            "log leaked user path: {line}"
        );
    }
}

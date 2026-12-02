//! Regression tests for R2: emitting `SessionUpdate::Player` when a late-committed
//! transcript line changes `current_line` after playback finishes or while paused.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{EntryState, LogEntry, SentenceId, Timestamp, UiUpdate};
use rtt_session::testing::{write_stub_audio_file, FakeEngineGate, FakePlayer, FakeRecorder};
use rtt_session::{SessionController, SessionControllerConfig, UtcOffset};
use rtt_session_core::{AudioCodec, PlayerStatus, SessionBackend, SessionCommand, SessionUpdate};
use rtt_testkit::ManualClock;

static R2_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const BASE_TS_MS: i64 = 1_795_608_000_000;

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = R2_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-r2-{label}-{}-{seq}",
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
    player: FakePlayer,
    clock: ManualClock,
) -> SessionController {
    let mut cfg = SessionControllerConfig::new(sessions_dir);
    cfg.utc_offset = kst();
    SessionController::new(
        cfg,
        Box::new(FakeRecorder::new()),
        Box::new(player),
        Arc::new(FakeEngineGate::new()),
        Arc::new(clock),
    )
}

#[test]
fn r2_late_done_after_playback_finished_emits_player_with_last_line() {
    let dir = TempDir::new("finished_line");
    let sessions_dir = dir.path().join("sessions");
    let ext = dir.path().join("clip_5093ms.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 5_093).unwrap();

    let player = FakePlayer::new();
    player.set_file_duration(&ext, Some(5_093));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(&sessions_dir, player.clone(), clock.clone());

    // Open external file (live_transcribing = true) and start playback.
    let open_u = ctrl.handle(SessionCommand::OpenFile(ext));
    assert!(open_u.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            duration_ms: Some(5_093),
            live_transcribing: true,
            current_line: None,
            ..
        })
    )));
    ctrl.handle(SessionCommand::PlayPause);
    assert!(ctrl.wants_tick());

    // (1) At 3826ms: sentence 1 finalizes (start = 3826 - 1500 = 2326ms), sentence 2 opens.
    player.set_position_ms(3_826);
    clock.advance_ms(300);
    ctrl.tick();
    let u1 = ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_826,
        "First sentence.",
        Some("첫 번째 문장."),
        EntryState::Done,
    ));
    assert_eq!(u1.len(), 2);
    assert!(matches!(&u1[0], SessionUpdate::TranscriptUpsert(l) if l.sentence == 1));
    assert!(matches!(
        &u1[1],
        SessionUpdate::Player(PlayerStatus::Open {
            current_line: Some(0),
            ..
        })
    ));

    // Sentence 2 opens at 3826ms -> start_pos = 2326ms.
    assert!(ctrl
        .on_ui_update(&entry_upsert(
            2,
            BASE_TS_MS + 3_826,
            "Second sentence opening",
            None,
            EntryState::Open
        ))
        .is_empty());

    // (2) At 5093ms: audio finishes -> tick() emits finished=true with current_line=Some(0),
    //     and wants_tick() becomes false.
    player.set_position_ms(5_093);
    player.mark_finished();
    clock.advance_ms(300);
    let finish_u = ctrl.tick();
    assert!(finish_u.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 5_093,
            finished: true,
            playing: false,
            current_line: Some(0),
            ..
        })
    )));
    assert!(!ctrl.wants_tick());

    // (3) After playback finished, sentence 2 finally closes (Done).
    let late_u = ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 5_200,
        "Second sentence finalized late.",
        Some("늦게 확정된 마지막 문장."),
        EntryState::Done,
    ));
    assert_eq!(late_u.len(), 2);
    assert!(matches!(
        &late_u[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 2 && l.pos.offset_ms == 2_326
    ));
    assert!(matches!(
        &late_u[1],
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 5_093,
            finished: true,
            playing: false,
            current_line: Some(1),
            ..
        })
    ));

    // Also verify paused state: seek to 4000ms (paused), commit sentence 3 -> emits Player with Some(2).
    ctrl.handle(SessionCommand::SeekTo(4_000));
    assert!(!ctrl.wants_tick());
    let paused_u = ctrl.on_ui_update(&entry_upsert(
        3,
        BASE_TS_MS + 6_000,
        "Committed while paused.",
        Some("일시정지 중 확정."),
        EntryState::Done,
    ));
    assert_eq!(paused_u.len(), 2);
    assert!(matches!(&paused_u[0], SessionUpdate::TranscriptUpsert(l) if l.sentence == 3));
    assert!(matches!(
        &paused_u[1],
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 4_000,
            playing: false,
            current_line: Some(2),
            ..
        })
    ));
}

#[test]
fn r2_commit_without_current_line_change_does_not_emit_player() {
    let dir = TempDir::new("no_redundant_player");
    let sessions_dir = dir.path().join("sessions");
    let ext = dir.path().join("clip.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 10_000).unwrap();

    let player = FakePlayer::new();
    player.set_file_duration(&ext, Some(10_000));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(&sessions_dir, player.clone(), clock.clone());

    ctrl.handle(SessionCommand::OpenFile(ext));
    ctrl.handle(SessionCommand::PlayPause);

    // Commit sentence 1 at 4000ms -> current_line changes None -> Some(0) (emits Player once).
    player.set_position_ms(4_000);
    clock.advance_ms(300);
    ctrl.tick();
    let first = ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 4_000,
        "Initial sentence.",
        Some("초기 문장."),
        EntryState::Done,
    ));
    assert_eq!(first.len(), 2);
    assert!(matches!(&first[1], SessionUpdate::Player(_)));

    // Case A: Repeated Done revision for sentence 1 -> current_line stays Some(0), NO Player update.
    let revised = ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 4_500,
        "Initial sentence revised.",
        Some("수정된 문장."),
        EntryState::Done,
    ));
    assert_eq!(revised.len(), 1);
    assert!(matches!(&revised[0], SessionUpdate::TranscriptUpsert(_)));
    assert!(!revised
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(_))));

    // Case B: Sentence 2 opens at 5000ms (start = 3500ms), then user seeks back to 500ms (current_line = None).
    // When sentence 2 closes later, current_line remains None -> NO Player update.
    player.set_position_ms(5_000);
    clock.advance_ms(300);
    ctrl.tick();
    ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 5_000,
        "Future sentence",
        None,
        EntryState::Open,
    ));
    ctrl.handle(SessionCommand::SeekTo(500));

    let future_done = ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 5_500,
        "Future sentence finalized.",
        Some("뒤쪽 문장 확정."),
        EntryState::Done,
    ));
    assert_eq!(future_done.len(), 1);
    assert!(matches!(
        &future_done[0],
        SessionUpdate::TranscriptUpsert(_)
    ));
    assert!(!future_done
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(_))));
}

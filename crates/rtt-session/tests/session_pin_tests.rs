//! Behavioral pinning tests for `SessionController` seek paths and list refresh sites
//! (`docs/finaltidy-plan.md` sections 1.1, 2.1, 3, and 4.1 S-P1..S-P7).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use rtt_core::{EntryState, LogEntry, SentenceId, Timestamp, UiUpdate};
use rtt_session::testing::{write_stub_audio_file, FakeEngineGate, FakePlayer, FakeRecorder};
use rtt_session::{
    PartRecord, SessionController, SessionControllerConfig, SessionManifest, SessionStore,
    UtcOffset, MANIFEST_VERSION,
};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, PartInfo, PartOrigin, PlayerStatus, Recorder,
    RecorderConfig, SessionBackend, SessionCommand, SessionId, SessionSummary, SessionUpdate,
    TranscriptLine,
};
use rtt_testkit::ManualClock;

static PIN_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const BASE_TS_MS: i64 = 1_795_608_000_000;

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
            "rtt-session-pin-{label}-{}-{seq}",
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

fn make_controller(
    sessions_dir: &Path,
    recorder: FakeRecorder,
    player: FakePlayer,
    clock: ManualClock,
) -> SessionController {
    let mut cfg = SessionControllerConfig::new(sessions_dir);
    cfg.utc_offset = kst();
    SessionController::new(
        cfg,
        Box::new(recorder),
        Box::new(player),
        Arc::new(FakeEngineGate::new()),
        Arc::new(clock),
    )
}

fn part_record(
    index: u32,
    file: &str,
    duration_ms: u64,
    sample_rate: u32,
    channels: u16,
) -> PartRecord {
    PartRecord {
        index,
        file: file.to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Wav),
        sample_rate,
        channels,
        duration_ms,
        started_at: Timestamp::from_millis(BASE_TS_MS),
        complete: true,
        mic: None,
    }
}

fn transcript_line(
    sentence: u64,
    part: u32,
    offset_ms: u64,
    end_ms: u64,
    source: &str,
    translation: Option<&str>,
) -> TranscriptLine {
    TranscriptLine {
        sentence,
        pos: AudioPos { part, offset_ms },
        end_ms: Some(end_ms),
        at: Timestamp::from_millis(BASE_TS_MS + offset_ms as i64),
        source: source.to_string(),
        translation: translation.map(ToOwned::to_owned),
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

struct SeededSession {
    id: SessionId,
    part_paths: Vec<PathBuf>,
}

fn seed_session(
    sessions_dir: &Path,
    id: &str,
    name: &str,
    parts: Vec<(PartRecord, u64)>,
    lines: &[TranscriptLine],
) -> SeededSession {
    let store = SessionStore::new(sessions_dir.to_path_buf(), kst());
    let sid = SessionId(id.to_string());
    let sdir = sessions_dir.join(id);
    fs::create_dir_all(&sdir).expect("create session dir");

    let mut part_records = Vec::with_capacity(parts.len());
    let mut part_paths = Vec::with_capacity(parts.len());
    for (rec, stub_dur_ms) in parts {
        let path = sdir.join(&rec.file);
        write_stub_audio_file(&path, AudioCodec::Wav, 48_000, 1, stub_dur_ms)
            .expect("write stub audio");
        part_paths.push(path);
        part_records.push(rec);
    }

    let manifest = SessionManifest {
        version: MANIFEST_VERSION,
        id: sid.clone(),
        name: name.to_string(),
        created_at: Timestamp::from_millis(BASE_TS_MS),
        updated_at: Timestamp::from_millis(BASE_TS_MS),
        parts: part_records,
    };
    store.save_manifest(&manifest).expect("save manifest");

    for line in lines {
        store
            .append_transcript_line(&sid, line)
            .expect("append transcript line");
    }

    SeededSession {
        id: sid,
        part_paths,
    }
}

fn summary_literal(
    id: &str,
    name: &str,
    total_duration_ms: u64,
    parts: u32,
    lines: u32,
    has_translation: bool,
    external: bool,
) -> SessionSummary {
    SessionSummary {
        id: SessionId(id.to_string()),
        name: name.to_string(),
        created_at: Timestamp::from_millis(BASE_TS_MS),
        total_duration_ms,
        parts,
        lines,
        has_translation,
        external,
        missing_media: false,
    }
}

// ============================================================================
// S-P1: SeekTo within same part (paused / playing) + immediate tick
// ============================================================================

#[test]
fn pin_session_s_p1_seek_to_same_part_paused_and_tick() {
    let dir = TempDir::new("s_p1_paused");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 0, 2_000, "First line", Some("Tr 1")),
        transcript_line(2, 1, 10_000, 12_000, "Second line", Some("Tr 2")),
        transcript_line(3, 1, 20_000, 22_000, "Third line", Some("Tr 3")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100000",
        "Same Part Session",
        vec![(part_record(1, "part-001.wav", 30_000, 48_000, 1), 30_000)],
        &lines,
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[0], Some(30_000));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    clear_thread_logs();
    let seek_updates = ctrl.handle(SessionCommand::SeekTo(12_500));
    assert_eq!(
        seek_updates,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100000".to_string()),
            title: "Same Part Session".to_string(),
            duration_ms: Some(30_000),
            position_ms: 12_500,
            playing: false,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );
    assert!(take_thread_logs().is_empty());

    // Immediately after seek, last_emitted_sec == 12 so tick at +500ms emits nothing.
    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());

    // Advancing within the same second still emits nothing.
    player.set_position_ms(12_900);
    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());

    // Crossing into second 13 emits Player at 13_000.
    player.set_position_ms(13_000);
    clock.advance_ms(500);
    assert_eq!(
        ctrl.tick(),
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100000".to_string()),
            title: "Same Part Session".to_string(),
            duration_ms: Some(30_000),
            position_ms: 13_000,
            playing: false,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );
}

#[test]
fn pin_session_s_p1_seek_to_same_part_playing_and_tick() {
    let dir = TempDir::new("s_p1_playing");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 0, 2_000, "First line", Some("Tr 1")),
        transcript_line(2, 1, 10_000, 12_000, "Second line", Some("Tr 2")),
        transcript_line(3, 1, 20_000, 22_000, "Third line", Some("Tr 3")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100100",
        "Playing Session",
        vec![(part_record(1, "part-001.wav", 30_000, 48_000, 1), 30_000)],
        &lines,
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[0], Some(30_000));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    ctrl.handle(SessionCommand::PlayPause);

    clear_thread_logs();
    let seek_updates = ctrl.handle(SessionCommand::SeekTo(15_200));
    assert_eq!(
        seek_updates,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100100".to_string()),
            title: "Playing Session".to_string(),
            duration_ms: Some(30_000),
            position_ms: 15_200,
            playing: true,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );
    assert!(take_thread_logs().is_empty());

    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
}

// ============================================================================
// S-P2: SeekTo to another part (manifest updated vs already known)
// ============================================================================

#[test]
fn pin_session_s_p2_seek_to_other_part_discovers_duration_and_updates_manifest() {
    let dir = TempDir::new("s_p2_discover");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 1_000, 3_000, "Part one", Some("Tr 1")),
        transcript_line(2, 2, 2_000, 4_000, "Part two", Some("Tr 2")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100200",
        "Two Part Discover",
        vec![
            (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
            (part_record(2, "part-002.wav", 0, 0, 0), 20_000),
        ],
        &lines,
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[1], Some(20_000));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    clock.advance_ms(5_000);
    clear_thread_logs();
    let seek_updates = ctrl.handle(SessionCommand::SeekTo(14_000));
    assert_eq!(
        seek_updates,
        vec![
            SessionUpdate::List(vec![summary_literal(
                "20261125-100200",
                "Two Part Discover",
                30_000,
                2,
                2,
                true,
                false,
            )]),
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-100200".to_string()),
                title: "Two Part Discover".to_string(),
                duration_ms: Some(30_000),
                position_ms: 14_000,
                playing: false,
                finished: false,
                current_line: Some(1),
                live_transcribing: false,
            }),
        ]
    );
    assert!(take_thread_logs().is_empty());

    let manifest = ctrl
        .store()
        .load_manifest(&seeded.id)
        .expect("reload manifest");
    assert_eq!(manifest.parts[0].duration_ms, 10_000);
    assert_eq!(manifest.parts[1].duration_ms, 20_000);
    assert_eq!(manifest.parts[1].sample_rate, 48_000);
    assert_eq!(manifest.parts[1].channels, 1);
    assert_eq!(
        manifest.updated_at,
        Timestamp::from_millis(BASE_TS_MS + 5_000)
    );

    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
}

#[test]
fn pin_session_s_p2_seek_to_other_part_duration_already_known() {
    let dir = TempDir::new("s_p2_known");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 1_000, 3_000, "Part one", Some("Tr 1")),
        transcript_line(2, 2, 2_000, 4_000, "Part two", Some("Tr 2")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100300",
        "Two Part Known",
        vec![
            (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
            (part_record(2, "part-002.wav", 20_000, 48_000, 1), 20_000),
        ],
        &lines,
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    ctrl.handle(SessionCommand::PlayPause);

    clock.advance_ms(5_000);
    clear_thread_logs();
    let seek_updates = ctrl.handle(SessionCommand::SeekTo(16_000));
    assert_eq!(
        seek_updates,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100300".to_string()),
            title: "Two Part Known".to_string(),
            duration_ms: Some(30_000),
            position_ms: 16_000,
            playing: true,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );
    assert!(take_thread_logs().is_empty());

    let manifest = ctrl
        .store()
        .load_manifest(&seeded.id)
        .expect("reload manifest");
    assert_eq!(manifest.updated_at, Timestamp::from_millis(BASE_TS_MS));

    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
}

// ============================================================================
// S-P3: SeekToLine (same part / different part / missing line index)
// ============================================================================

#[test]
fn pin_session_s_p3_seek_to_line_same_part() {
    let dir = TempDir::new("s_p3_same");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 0, 2_000, "Line zero", Some("Tr 0")),
        transcript_line(2, 1, 5_000, 7_000, "Line one", Some("Tr 1")),
        transcript_line(3, 2, 4_000, 6_000, "Line two", Some("Tr 2")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100400",
        "Seek Line Same",
        vec![
            (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
            (part_record(2, "part-002.wav", 20_000, 48_000, 1), 20_000),
        ],
        &lines,
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    clear_thread_logs();
    let u_paused = ctrl.handle(SessionCommand::SeekToLine(1));
    assert_eq!(
        u_paused,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100400".to_string()),
            title: "Seek Line Same".to_string(),
            duration_ms: Some(30_000),
            position_ms: 5_000,
            playing: false,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );
    assert!(take_thread_logs().is_empty());
    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());

    ctrl.handle(SessionCommand::PlayPause);
    let u_playing = ctrl.handle(SessionCommand::SeekToLine(0));
    assert_eq!(
        u_playing,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100400".to_string()),
            title: "Seek Line Same".to_string(),
            duration_ms: Some(30_000),
            position_ms: 0,
            playing: true,
            finished: false,
            current_line: Some(0),
            live_transcribing: false,
        })]
    );
    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
}

#[test]
fn pin_session_s_p3_seek_to_line_other_part_known_and_unknown_duration() {
    // Part A: known duration -> no List update.
    {
        let dir = TempDir::new("s_p3_other_known");
        let sessions_dir = dir.path().join("sessions");
        let lines = vec![
            transcript_line(1, 1, 1_000, 2_000, "Line zero", Some("Tr 0")),
            transcript_line(2, 2, 4_000, 6_000, "Line one", Some("Tr 1")),
        ];
        let seeded = seed_session(
            &sessions_dir,
            "20261125-100500",
            "Seek Line Known",
            vec![
                (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
                (part_record(2, "part-002.wav", 20_000, 48_000, 1), 20_000),
            ],
            &lines,
        );

        let player = FakePlayer::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);
        let mut ctrl = make_controller(
            &sessions_dir,
            FakeRecorder::new(),
            player.clone(),
            clock.clone(),
        );
        ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
        ctrl.handle(SessionCommand::PlayPause);

        let updates = ctrl.handle(SessionCommand::SeekToLine(1));
        assert_eq!(
            updates,
            vec![SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-100500".to_string()),
                title: "Seek Line Known".to_string(),
                duration_ms: Some(30_000),
                position_ms: 14_000,
                playing: true,
                finished: false,
                current_line: Some(1),
                live_transcribing: false,
            })]
        );
        clock.advance_ms(500);
        assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
    }

    // Part B: unknown part 2 duration -> List before Player, manifest updated.
    {
        let dir = TempDir::new("s_p3_other_discover");
        let sessions_dir = dir.path().join("sessions");
        let lines = vec![
            transcript_line(1, 1, 1_000, 2_000, "Line zero", Some("Tr 0")),
            transcript_line(2, 2, 4_000, 6_000, "Line one", Some("Tr 1")),
        ];
        let seeded = seed_session(
            &sessions_dir,
            "20261125-100501",
            "Seek Line Discover",
            vec![
                (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
                (part_record(2, "part-002.wav", 0, 0, 0), 20_000),
            ],
            &lines,
        );

        let player = FakePlayer::new();
        player.set_file_duration(&seeded.part_paths[1], Some(20_000));
        let clock = ManualClock::from_millis(BASE_TS_MS);
        let mut ctrl = make_controller(
            &sessions_dir,
            FakeRecorder::new(),
            player.clone(),
            clock.clone(),
        );
        ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

        clock.advance_ms(2_000);
        let updates = ctrl.handle(SessionCommand::SeekToLine(1));
        assert_eq!(
            updates,
            vec![
                SessionUpdate::List(vec![summary_literal(
                    "20261125-100501",
                    "Seek Line Discover",
                    30_000,
                    2,
                    2,
                    true,
                    false,
                )]),
                SessionUpdate::Player(PlayerStatus::Open {
                    session: SessionId("20261125-100501".to_string()),
                    title: "Seek Line Discover".to_string(),
                    duration_ms: Some(30_000),
                    position_ms: 14_000,
                    playing: false,
                    finished: false,
                    current_line: Some(1),
                    live_transcribing: false,
                }),
            ]
        );
        let manifest = ctrl.store().load_manifest(&seeded.id).expect("manifest");
        assert_eq!(manifest.parts[1].duration_ms, 20_000);
        assert_eq!(
            manifest.updated_at,
            Timestamp::from_millis(BASE_TS_MS + 2_000)
        );
        clock.advance_ms(500);
        assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
    }
}

#[test]
fn pin_session_s_p3_seek_to_line_missing_index() {
    let dir = TempDir::new("s_p3_missing");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![transcript_line(1, 1, 1_000, 2_000, "Only line", None)];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100600",
        "Missing Line",
        vec![(part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000)],
        &lines,
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(&sessions_dir, FakeRecorder::new(), player, clock);

    // Closed player -> no updates.
    assert_eq!(
        ctrl.handle(SessionCommand::SeekToLine(0)),
        Vec::<SessionUpdate>::new()
    );

    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    assert_eq!(
        ctrl.handle(SessionCommand::SeekToLine(99)),
        Vec::<SessionUpdate>::new()
    );
}

// ============================================================================
// S-P4: fail_next_seek on SeekTo and SeekToLine
// ============================================================================

#[test]
fn pin_session_s_p4_fail_next_seek_on_seek_to_and_seek_to_line() {
    let dir = TempDir::new("s_p4");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 0, 2_000, "Line 0", Some("Tr 0")),
        transcript_line(2, 1, 6_000, 8_000, "Line 1", Some("Tr 1")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100700",
        "Seek Fail Session",
        vec![(part_record(1, "part-001.wav", 20_000, 48_000, 1), 20_000)],
        &lines,
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    // Move underlying player position without emitting so sync_player_after_seek_error must resync.
    player.set_position_ms(4_200);
    player.fail_next_seek(AudioError::new(
        AudioErrorKind::Backend,
        "seek failure detail",
    ));
    clear_thread_logs();
    let seek_err_updates = ctrl.handle(SessionCommand::SeekTo(12_000));
    assert_eq!(
        seek_err_updates,
        vec![
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-100700".to_string()),
                title: "Seek Fail Session".to_string(),
                duration_ms: Some(20_000),
                position_ms: 4_200,
                playing: false,
                finished: false,
                current_line: Some(0),
                live_transcribing: false,
            }),
            SessionUpdate::Error("Could not seek: Backend: seek failure detail".to_string()),
        ]
    );
    assert!(take_thread_logs().is_empty());

    // Confirm S-1 updated last_emitted_sec = 4 inside sync_player_after_seek_error.
    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());

    // SeekToLine failure uses "Could not jump to line: {err}".
    player.set_position_ms(7_300);
    player.fail_next_seek(AudioError::new(
        AudioErrorKind::Backend,
        "jump failure detail",
    ));
    clear_thread_logs();
    let line_err_updates = ctrl.handle(SessionCommand::SeekToLine(1));
    assert_eq!(
        line_err_updates,
        vec![
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-100700".to_string()),
                title: "Seek Fail Session".to_string(),
                duration_ms: Some(20_000),
                position_ms: 7_300,
                playing: false,
                finished: false,
                current_line: Some(1),
                live_transcribing: false,
            }),
            SessionUpdate::Error(
                "Could not jump to line: Backend: jump failure detail".to_string()
            ),
        ]
    );
    assert!(take_thread_logs().is_empty());

    clock.advance_ms(500);
    assert_eq!(ctrl.tick(), Vec::<SessionUpdate>::new());
}

// ============================================================================
// S-P5: fail_next_load when switching part on SeekTo and SeekToLine
// ============================================================================

#[test]
fn pin_session_s_p5_fail_next_load_on_seek_to_and_seek_to_line() {
    let make_two_part = |label: &str, id: &str| {
        let dir = TempDir::new(label);
        let sessions_dir = dir.path().join("sessions");
        let lines = vec![
            transcript_line(1, 1, 0, 2_000, "Part 1 line", Some("Tr 1")),
            transcript_line(2, 2, 3_000, 5_000, "Part 2 line", Some("Tr 2")),
        ];
        let seeded = seed_session(
            &sessions_dir,
            id,
            "Switch Fail Session",
            vec![
                (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
                (part_record(2, "part-002.wav", 10_000, 48_000, 1), 10_000),
            ],
            &lines,
        );
        (dir, sessions_dir, seeded)
    };

    // SeekTo across parts with load failure.
    {
        let (_dir, sessions_dir, seeded) = make_two_part("s_p5_seek", "20261125-100800");
        let player = FakePlayer::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);
        let mut ctrl = make_controller(
            &sessions_dir,
            FakeRecorder::new(),
            player.clone(),
            clock.clone(),
        );
        ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
        player.set_position_ms(3_100);
        player.fail_next_load(AudioError::new(AudioErrorKind::Io, "disk read failed"));

        clear_thread_logs();
        let updates = ctrl.handle(SessionCommand::SeekTo(15_000));
        assert_eq!(
            updates,
            vec![
                SessionUpdate::Player(PlayerStatus::Open {
                    session: SessionId("20261125-100800".to_string()),
                    title: "Switch Fail Session".to_string(),
                    duration_ms: Some(20_000),
                    position_ms: 0,
                    playing: false,
                    finished: false,
                    current_line: Some(0),
                    live_transcribing: false,
                }),
                SessionUpdate::Error("Could not switch part: Io: disk read failed".to_string()),
            ]
        );
        assert!(take_thread_logs().is_empty());
    }

    // SeekToLine across parts with load failure.
    {
        let (_dir, sessions_dir, seeded) = make_two_part("s_p5_line", "20261125-100801");
        let player = FakePlayer::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);
        let mut ctrl = make_controller(
            &sessions_dir,
            FakeRecorder::new(),
            player.clone(),
            clock.clone(),
        );
        ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
        player.set_position_ms(3_100);
        player.fail_next_load(AudioError::new(AudioErrorKind::Io, "part 2 missing"));

        clear_thread_logs();
        let updates = ctrl.handle(SessionCommand::SeekToLine(1));
        assert_eq!(
            updates,
            vec![
                SessionUpdate::Player(PlayerStatus::Open {
                    session: SessionId("20261125-100801".to_string()),
                    title: "Switch Fail Session".to_string(),
                    duration_ms: Some(20_000),
                    position_ms: 0,
                    playing: false,
                    finished: false,
                    current_line: Some(0),
                    live_transcribing: false,
                }),
                SessionUpdate::Error("Could not switch part: Io: part 2 missing".to_string()),
            ]
        );
        assert!(take_thread_logs().is_empty());
    }
}

// ============================================================================
// S-P6: SeekTo backward after last part finished
// ============================================================================

#[test]
fn pin_session_s_p6_seek_backward_after_last_part_finished() {
    let dir = TempDir::new("s_p6");
    let sessions_dir = dir.path().join("sessions");
    let lines = vec![
        transcript_line(1, 1, 0, 2_000, "Part 1 line", Some("Tr 1")),
        transcript_line(2, 2, 2_000, 4_000, "Part 2 line", Some("Tr 2")),
    ];
    let seeded = seed_session(
        &sessions_dir,
        "20261125-100900",
        "Finish And Rewind",
        vec![
            (part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000),
            (part_record(2, "part-002.wav", 10_000, 48_000, 1), 10_000),
        ],
        &lines,
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    ctrl.handle(SessionCommand::PlayPause);

    // Finish part 1 -> tick advances to part 2 and keeps playing.
    player.mark_finished();
    clock.advance_ms(500);
    let advance = ctrl.tick();
    assert_eq!(
        advance,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100900".to_string()),
            title: "Finish And Rewind".to_string(),
            duration_ms: Some(20_000),
            position_ms: 10_000,
            playing: true,
            finished: false,
            current_line: Some(0),
            live_transcribing: false,
        })]
    );

    // Finish part 2 -> finished = true, playing = false.
    player.mark_finished();
    clock.advance_ms(500);
    let ended = ctrl.tick();
    assert_eq!(
        ended,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100900".to_string()),
            title: "Finish And Rewind".to_string(),
            duration_ms: Some(20_000),
            position_ms: 20_000,
            playing: false,
            finished: true,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );

    // Seek backward within last part: finished clears, stays paused.
    let back_same = ctrl.handle(SessionCommand::SeekTo(15_000));
    assert_eq!(
        back_same,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100900".to_string()),
            title: "Finish And Rewind".to_string(),
            duration_ms: Some(20_000),
            position_ms: 15_000,
            playing: false,
            finished: false,
            current_line: Some(1),
            live_transcribing: false,
        })]
    );

    // Finish again, then seek backward across into part 1.
    ctrl.handle(SessionCommand::PlayPause);
    player.mark_finished();
    clock.advance_ms(500);
    ctrl.tick();

    let back_part1 = ctrl.handle(SessionCommand::SeekTo(4_000));
    assert_eq!(
        back_part1,
        vec![SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261125-100900".to_string()),
            title: "Finish And Rewind".to_string(),
            duration_ms: Some(20_000),
            position_ms: 4_000,
            playing: false,
            finished: false,
            current_line: Some(0),
            live_transcribing: false,
        })]
    );
}

// ============================================================================
// S-P7: All remaining (c) push_refreshed_list sites
// ============================================================================

#[test]
fn pin_session_s_p7_rename_and_trash_refresh_list() {
    let dir = TempDir::new("s_p7_rename_trash");
    let sessions_dir = dir.path().join("sessions");
    let seeded = seed_session(
        &sessions_dir,
        "20261125-101000",
        "Original Name",
        vec![(part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000)],
        &[],
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(&sessions_dir, FakeRecorder::new(), player, clock);
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    // Rename while open emits Player then refreshed List (:1928).
    let rename_updates = ctrl.handle(SessionCommand::Rename {
        id: seeded.id.clone(),
        name: "  Renamed Title  ".to_string(),
    });
    assert_eq!(
        rename_updates,
        vec![
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-101000".to_string()),
                title: "Renamed Title".to_string(),
                duration_ms: Some(10_000),
                position_ms: 0,
                playing: false,
                finished: false,
                current_line: None,
                live_transcribing: true,
            }),
            SessionUpdate::List(vec![summary_literal(
                "20261125-101000",
                "Renamed Title",
                10_000,
                1,
                0,
                false,
                false,
            )]),
        ]
    );

    // Close player then Trash emits refreshed empty List (:1956).
    ctrl.handle(SessionCommand::ClosePlayer);
    let trash_updates = ctrl.handle(SessionCommand::Trash(seeded.id.clone()));
    assert_eq!(trash_updates, vec![SessionUpdate::List(vec![])]);
}

#[test]
fn pin_session_s_p7_recorder_start_failure_refreshes_list() {
    struct FlacFallbackFailRecorder;

    impl Recorder for FlacFallbackFailRecorder {
        fn start(&mut self, _out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
            if cfg.codec == AudioCodec::Flac {
                Err(AudioError::new(
                    AudioErrorKind::Unsupported,
                    "flac unsupported",
                ))
            } else {
                Err(AudioError::new(
                    AudioErrorKind::NoDevice,
                    "wav device missing",
                ))
            }
        }

        fn is_recording(&self) -> bool {
            false
        }

        fn elapsed_ms(&self) -> u64 {
            0
        }

        fn level(&self) -> rtt_session_core::Level {
            rtt_session_core::Level::default()
        }

        fn stop(&mut self) -> Result<PartInfo, AudioError> {
            Err(AudioError::new(AudioErrorKind::NotLoaded, "not recording"))
        }

        fn take_failure(&mut self) -> Option<AudioError> {
            None
        }
    }

    let dir = TempDir::new("s_p7_rec_fail");
    let sessions_dir = dir.path().join("sessions");
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut cfg = SessionControllerConfig::new(&sessions_dir);
    cfg.utc_offset = kst();
    let mut ctrl = SessionController::new(
        cfg,
        Box::new(FlacFallbackFailRecorder),
        Box::new(FakePlayer::new()),
        Arc::new(FakeEngineGate::new()),
        Arc::new(clock),
    );

    clear_thread_logs();
    let updates = ctrl.handle(SessionCommand::ToggleRecording);
    // BASE_TS_MS = 1_795_608_000_000 ms -> 2026-11-25T21:00:00+09:00 -> id "20261125-210000"
    assert_eq!(
        updates,
        vec![
            SessionUpdate::List(vec![SessionSummary {
                id: SessionId("20261125-210000".to_string()),
                name: "20261125-210000".to_string(),
                created_at: Timestamp::from_millis(BASE_TS_MS),
                total_duration_ms: 0,
                parts: 0,
                lines: 0,
                has_translation: false,
                external: false,
                missing_media: false,
            }]),
            SessionUpdate::Error(
                "Could not start recording: NoDevice: wav device missing".to_string()
            ),
        ]
    );
    assert_eq!(
        take_thread_logs(),
        vec![(
            log::Level::Warn,
            "rtt_session::controller".to_string(),
            "session 20261125-210000: recorder.start failed (NoDevice)".to_string(),
        )]
    );
}

#[test]
fn pin_session_s_p7_tick_discovers_part_duration_refreshes_list() {
    let dir = TempDir::new("s_p7_tick_dur");
    let sessions_dir = dir.path().join("sessions");
    let seeded = seed_session(
        &sessions_dir,
        "20261125-101100",
        "Unknown Dur Tick",
        vec![(part_record(1, "part-001.wav", 0, 48_000, 1), 0)],
        &[],
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[0], None);
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    ctrl.handle(SessionCommand::PlayPause);

    player.set_position_ms(7_500);
    player.mark_finished();
    clock.advance_ms(500);

    let tick_updates = ctrl.tick();
    assert_eq!(
        tick_updates,
        vec![
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-101100".to_string()),
                title: "Unknown Dur Tick".to_string(),
                duration_ms: Some(7_500),
                position_ms: 7_500,
                playing: false,
                finished: true,
                current_line: None,
                live_transcribing: true,
            }),
            SessionUpdate::List(vec![summary_literal(
                "20261125-101100",
                "Unknown Dur Tick",
                7_500,
                1,
                0,
                false,
                false,
            )]),
        ]
    );
}

#[test]
fn pin_session_s_p7_play_pause_restart_refreshes_list_on_manifest_update() {
    let dir = TempDir::new("s_p7_play_pause");
    let sessions_dir = dir.path().join("sessions");
    let seeded = seed_session(
        &sessions_dir,
        "20261125-101200",
        "Restart From End",
        vec![
            (part_record(1, "part-001.wav", 0, 48_000, 1), 0),
            (part_record(2, "part-002.wav", 10_000, 48_000, 1), 10_000),
        ],
        &[],
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[0], None);
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    // Jump into part 2, play to finish on part 2.
    ctrl.handle(SessionCommand::SeekTo(5_000));
    ctrl.handle(SessionCommand::PlayPause);
    player.mark_finished();
    clock.advance_ms(500);
    ctrl.tick();

    // Now part 1 reports its duration when reloaded by PlayPause restart (:2066).
    player.set_file_duration(&seeded.part_paths[0], Some(8_000));
    let restart_updates = ctrl.handle(SessionCommand::PlayPause);
    assert_eq!(
        restart_updates,
        vec![
            SessionUpdate::List(vec![summary_literal(
                "20261125-101200",
                "Restart From End",
                18_000,
                2,
                0,
                false,
                false,
            )]),
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-101200".to_string()),
                title: "Restart From End".to_string(),
                duration_ms: Some(18_000),
                position_ms: 0,
                playing: true,
                finished: false,
                current_line: None,
                live_transcribing: true,
            }),
        ]
    );
}

#[test]
fn pin_session_s_p7_close_player_with_dirty_transcript_refreshes_list() {
    let dir = TempDir::new("s_p7_close_dirty");
    let sessions_dir = dir.path().join("sessions");
    let seeded = seed_session(
        &sessions_dir,
        "20261125-101300",
        "Dirty Close",
        vec![(part_record(1, "part-001.wav", 10_000, 48_000, 1), 10_000)],
        &[],
    );

    let player = FakePlayer::new();
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(&sessions_dir, FakeRecorder::new(), player.clone(), clock);
    ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));

    player.set_position_ms(2_000);
    ctrl.on_ui_update(&UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(BASE_TS_MS + 2_000),
        source: "Live line".to_string(),
        translation: Some("Translated".to_string()),
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }));

    // ClosePlayer refreshes summaries (:1591) before emitting Player(Closed).
    let close_updates = ctrl.handle(SessionCommand::ClosePlayer);
    assert_eq!(
        close_updates,
        vec![
            SessionUpdate::List(vec![summary_literal(
                "20261125-101300",
                "Dirty Close",
                10_000,
                1,
                1,
                true,
                false,
            )]),
            SessionUpdate::Player(PlayerStatus::Closed),
        ]
    );
}

#[test]
fn pin_session_s_p7_open_session_manifest_updated_and_open_file_refresh_list() {
    let dir = TempDir::new("s_p7_open");
    let sessions_dir = dir.path().join("sessions");
    let seeded = seed_session(
        &sessions_dir,
        "20261125-101400",
        "Open Updates Duration",
        vec![(part_record(1, "part-001.wav", 0, 0, 0), 12_000)],
        &[],
    );

    let player = FakePlayer::new();
    player.set_file_duration(&seeded.part_paths[0], Some(12_000));
    let clock = ManualClock::from_millis(BASE_TS_MS);
    let mut ctrl = make_controller(
        &sessions_dir,
        FakeRecorder::new(),
        player.clone(),
        clock.clone(),
    );

    // OpenSession discovers duration -> emits List before Transcript and Player (:1505).
    let open_updates = ctrl.handle(SessionCommand::OpenSession(seeded.id.clone()));
    assert_eq!(
        open_updates,
        vec![
            SessionUpdate::List(vec![summary_literal(
                "20261125-101400",
                "Open Updates Duration",
                12_000,
                1,
                0,
                false,
                false,
            )]),
            SessionUpdate::Transcript(vec![]),
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-101400".to_string()),
                title: "Open Updates Duration".to_string(),
                duration_ms: Some(12_000),
                position_ms: 0,
                playing: false,
                finished: false,
                current_line: None,
                live_transcribing: true,
            }),
        ]
    );

    // OpenFile creates external session -> list_needs_emit == true -> emits List before Transcript and Player.
    let ext_path = dir.path().join("sample-clip.wav");
    write_stub_audio_file(&ext_path, AudioCodec::Wav, 48_000, 1, 9_000).expect("write ext wav");
    clock.advance_ms(60_000);
    let open_file_updates = ctrl.handle(SessionCommand::OpenFile(ext_path));
    assert_eq!(
        open_file_updates,
        vec![
            SessionUpdate::List(vec![
                SessionSummary {
                    id: SessionId("20261125-210100".to_string()),
                    name: "sample-clip".to_string(),
                    created_at: Timestamp::from_millis(BASE_TS_MS + 60_000),
                    total_duration_ms: 9_000,
                    parts: 1,
                    lines: 0,
                    has_translation: false,
                    external: true,
                    missing_media: false,
                },
                summary_literal(
                    "20261125-101400",
                    "Open Updates Duration",
                    12_000,
                    1,
                    0,
                    false,
                    false,
                ),
            ]),
            SessionUpdate::Transcript(vec![]),
            SessionUpdate::Player(PlayerStatus::Open {
                session: SessionId("20261125-210100".to_string()),
                title: "sample-clip".to_string(),
                duration_ms: Some(9_000),
                position_ms: 0,
                playing: false,
                finished: false,
                current_line: None,
                live_transcribing: true,
            }),
        ]
    );
}

//! Unit and scenario tests covering session-plan sections 4.1 (S-1..S-10), 4.2 (C-1..C-10),
//! and all 10 required W7 scenarios. All tests run in isolated temp directories.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{
    EntryState, LogEntry, ReplyState, SentenceId, SourceStatus, StatsSnapshot, Timestamp, UiUpdate,
};
use rtt_session::testing::{
    build_minimal_flac_header, build_minimal_wav_header, write_stub_audio_file, FakeEngineGate,
    FakePlayer, FakeRecorder,
};
use rtt_session::{
    current_line_index, default_sessions_dir, format_transcript_txt, load_tui_config,
    parse_tui_config_str, probe_audio_file, save_tui_config, PartRecord, SessionController,
    SessionControllerConfig, SessionManifest, SessionStore, TuiConfig, UtcOffset, MANIFEST_VERSION,
};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, CaptureSource, EngineGate, Level, PartOrigin,
    PlayerStatus, Recorder, RecordingStatus, SessionBackend, SessionCommand, SessionId,
    SessionUpdate, TranscriptLine, WorkMode,
};
use rtt_testkit::ManualClock;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Fixed KST (+09:00) offset for deterministic folder names.
fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

/// 2026-11-25 12:00:00 UTC = 2026-11-25 21:00:00 +09:00.
const BASE_TS_MS: i64 = 1_795_608_000_000;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-test-{label}-{}-{seq}",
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

struct Harness {
    _dir: TempDir,
    sessions_dir: PathBuf,
    data_dir: PathBuf,
    recorder: FakeRecorder,
    player: FakePlayer,
    gate: FakeEngineGate,
    clock: ManualClock,
    ctrl: SessionController,
}

impl Harness {
    fn new(label: &str) -> Self {
        Self::with_config(label, |_| {})
    }

    fn with_config(label: &str, customize: impl FnOnce(&mut SessionControllerConfig)) -> Self {
        let dir = TempDir::new(label);
        let sessions_dir = dir.path().join("sessions");
        let data_dir = dir.path().join("data");
        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.data_dir = Some(data_dir.clone());
        cfg.utc_offset = kst();
        customize(&mut cfg);

        let recorder = FakeRecorder::new();
        let player = FakePlayer::new();
        let gate = FakeEngineGate::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);

        let ctrl = SessionController::new(
            cfg,
            Box::new(recorder.clone()),
            Box::new(player.clone()),
            Arc::new(gate.clone()),
            Arc::new(clock.clone()),
        );

        Self {
            _dir: dir,
            sessions_dir,
            data_dir,
            recorder,
            player,
            gate,
            clock,
            ctrl,
        }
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

// ============================================================================
// 4.1 Session Storage Rules (S-1 ~ S-10)
// ============================================================================

#[test]
fn s1_default_sessions_dir_and_collision_suffix() {
    let dir = TempDir::new("s1");
    let profile = dir.path().join("userprofile");
    let data = dir.path().join("appdata");

    // Without Documents folder, falls back to <data_dir>\sessions.
    assert_eq!(
        default_sessions_dir(Some(&profile), &data),
        data.join("sessions")
    );
    assert_eq!(default_sessions_dir(None, &data), data.join("sessions"));

    // With Documents folder present, uses <profile>\Documents\RTT.
    fs::create_dir_all(profile.join("Documents")).unwrap();
    assert_eq!(
        default_sessions_dir(Some(&profile), &data),
        profile.join("Documents").join("RTT")
    );

    // Collision suffix -2, -3 for identical local timestamp.
    let store = SessionStore::new(dir.path().join("sessions"), kst());
    let ts = Timestamp::from_millis(BASE_TS_MS);
    let m1 = store.create_session(ts, None).unwrap();
    let m2 = store.create_session(ts, None).unwrap();
    let m3 = store.create_session(ts, None).unwrap();
    assert_eq!(m1.id.0, "20261125-210000");
    assert_eq!(m2.id.0, "20261125-210000-2");
    assert_eq!(m3.id.0, "20261125-210000-3");
}

#[test]
fn s2_session_folder_files_layout() {
    let mut h = Harness::new("s2");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Hello world",
        Some("안녕하세요"),
        EntryState::Done,
    ));
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let session_dir = h.sessions_dir.join("20261125-210000");
    assert!(session_dir.join("session.json").is_file());
    assert!(session_dir.join("part-001.flac").is_file());
    assert!(session_dir.join("transcript.jsonl").is_file());
    assert!(session_dir.join("transcript.txt").is_file());
}

#[test]
fn s3_manifest_schema_atomic_write_and_incomplete_flag() {
    let mut h = Harness::new("s3");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let id = SessionId("20261125-210000".to_string());

    // Immediately after start, manifest records complete: false.
    let raw_start = fs::read_to_string(h.sessions_dir.join(&id.0).join("session.json")).unwrap();
    let json_start: serde_json::Value = serde_json::from_str(&raw_start).unwrap();
    assert_eq!(json_start["version"], 1);
    assert_eq!(json_start["id"], "20261125-210000");
    assert_eq!(json_start["parts"][0]["index"], 1);
    assert_eq!(json_start["parts"][0]["file"], "part-001.flac");
    assert_eq!(json_start["parts"][0]["origin"]["kind"], "recorded");
    assert_eq!(json_start["parts"][0]["codec"], "flac");
    assert_eq!(json_start["parts"][0]["complete"], false);

    // After stop, manifest is updated atomically with complete: true and PartInfo metadata.
    h.recorder.set_elapsed_ms(4_500);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let manifest = h.ctrl.store().load_manifest(&id).unwrap();
    assert_eq!(manifest.version, MANIFEST_VERSION);
    assert_eq!(manifest.parts.len(), 1);
    assert!(manifest.parts[0].complete);
    assert_eq!(manifest.parts[0].duration_ms, 4_500);
    assert_eq!(manifest.parts[0].sample_rate, 48_000);
    assert_eq!(manifest.parts[0].channels, 1);

    // Ensure no leftover .tmp files exist.
    let tmp_count = fs::read_dir(h.sessions_dir.join(&id.0))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .count();
    assert_eq!(tmp_count, 0);
}

#[test]
fn s4_transcript_jsonl_append_dedup_last_wins_and_sort_order() {
    let dir = TempDir::new("s4");
    let store = SessionStore::new(dir.path(), kst());
    let manifest = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), None)
        .unwrap();

    // Append out-of-order lines and a duplicate sentence revision.
    let lines = vec![
        TranscriptLine {
            sentence: 2,
            pos: AudioPos {
                part: 1,
                offset_ms: 5_000,
            },
            end_ms: Some(7_000),
            at: Timestamp::from_millis(BASE_TS_MS + 5_000),
            source: "Second draft".to_string(),
            translation: Some("두번째 초안".to_string()),
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 1,
            pos: AudioPos {
                part: 1,
                offset_ms: 1_000,
            },
            end_ms: Some(2_000),
            at: Timestamp::from_millis(BASE_TS_MS + 1_000),
            source: "First".to_string(),
            translation: Some("첫번째".to_string()),
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 2,
            pos: AudioPos {
                part: 1,
                offset_ms: 5_000,
            },
            end_ms: Some(8_000),
            at: Timestamp::from_millis(BASE_TS_MS + 8_000),
            source: "Second final".to_string(),
            translation: Some("두번째 최종".to_string()),
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 3,
            pos: AudioPos {
                part: 2,
                offset_ms: 500,
            },
            end_ms: Some(1_500),
            at: Timestamp::from_millis(BASE_TS_MS + 10_000),
            source: "Part two".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ];
    for line in &lines {
        store.append_transcript_line(&manifest.id, line).unwrap();
    }

    // File must retain all 4 appended lines (append-only).
    let raw = fs::read_to_string(store.session_dir(&manifest.id).join("transcript.jsonl")).unwrap();
    assert_eq!(raw.lines().count(), 4);

    // Loaded view deduplicates (last wins) and sorts by (part, offset_ms, sentence).
    let loaded = store.load_transcript(&manifest.id).unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.lines.len(), 3);
    assert_eq!(loaded.lines[0].sentence, 1);
    assert_eq!(loaded.lines[1].sentence, 2);
    assert_eq!(loaded.lines[1].source, "Second final");
    assert_eq!(loaded.lines[1].translation.as_deref(), Some("두번째 최종"));
    assert_eq!(loaded.lines[2].sentence, 3);
}

#[test]
fn s5_transcript_txt_format_cumulative_time_and_part_boundary() {
    let manifest = SessionManifest {
        version: 1,
        id: SessionId("20261125-210000".to_string()),
        name: "Test".to_string(),
        created_at: Timestamp::from_millis(BASE_TS_MS),
        updated_at: Timestamp::from_millis(BASE_TS_MS),
        parts: vec![
            PartRecord {
                index: 1,
                file: "part-001.flac".to_string(),
                origin: PartOrigin::Recorded,
                codec: Some(AudioCodec::Flac),
                sample_rate: 48_000,
                channels: 1,
                duration_ms: 65_000, // 00:01:05
                started_at: Timestamp::from_millis(BASE_TS_MS),
                complete: true,
                mic: None,
            },
            PartRecord {
                index: 2,
                file: "part-002.flac".to_string(),
                origin: PartOrigin::Recorded,
                codec: Some(AudioCodec::Flac),
                sample_rate: 48_000,
                channels: 1,
                duration_ms: 30_000,
                started_at: Timestamp::from_millis(BASE_TS_MS + 65_000),
                complete: true,
                mic: None,
            },
        ],
    };

    let lines = vec![
        TranscriptLine {
            sentence: 1,
            pos: AudioPos {
                part: 1,
                offset_ms: 5_000,
            },
            end_ms: Some(8_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "Good morning.".to_string(),
            translation: Some("좋은 아침입니다.".to_string()),
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 2,
            pos: AudioPos {
                part: 1,
                offset_ms: 12_000,
            },
            end_ms: Some(15_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "No translation line.".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 3,
            pos: AudioPos {
                part: 2,
                offset_ms: 10_000, // cumulative: 65s + 10s = 75s = 00:01:15
            },
            end_ms: Some(14_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "Back in part two.".to_string(),
            translation: Some("파트 2로 돌아왔습니다.".to_string()),
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ];

    let txt = format_transcript_txt(&manifest, &lines);
    let expected = "\
[00:00:05] Good morning.
좋은 아침입니다.

[00:00:12] No translation line.

--- part 2 ---

[00:01:15] Back in part two.
파트 2로 돌아왔습니다.
";
    assert_eq!(txt, expected);
}

#[test]
fn s6_trash_moves_folder_without_deleting_and_refuses_active() {
    let mut h = Harness::new("s6");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let id = SessionId("20261125-210000".to_string());

    // Refuse while recording.
    let res = h.ctrl.handle(SessionCommand::Trash(id.clone()));
    assert!(res.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert!(h.sessions_dir.join(&id.0).is_dir());

    // Stop recording, open in player -> refuse while open in player.
    h.recorder.set_elapsed_ms(2_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    h.ctrl.handle(SessionCommand::OpenSession(id.clone()));
    let res = h.ctrl.handle(SessionCommand::Trash(id.clone()));
    assert!(res.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert!(h.sessions_dir.join(&id.0).is_dir());

    // Close player -> Trash succeeds by moving folder to .trash/<id>-<unix_secs>.
    h.ctrl.handle(SessionCommand::ClosePlayer);
    h.ctrl.handle(SessionCommand::Trash(id.clone()));
    assert!(!h.sessions_dir.join(&id.0).exists());

    let unix_secs = BASE_TS_MS / 1_000;
    let trashed = h
        .sessions_dir
        .join(".trash")
        .join(format!("{}-{unix_secs}", id.0));
    assert!(trashed.is_dir());
    assert!(trashed.join("session.json").is_file());
    assert!(trashed.join("part-001.flac").is_file());
}

#[test]
fn s7_external_file_reuses_session_and_detects_missing_media() {
    let mut h = Harness::new("s7");
    let audio_path = h._dir.path().join("external_clip.wav");
    write_stub_audio_file(&audio_path, AudioCodec::Wav, 16_000, 1, 3_000).unwrap();

    // Open external file -> creates session without copying audio into session folder.
    let updates = h.ctrl.handle(SessionCommand::OpenFile(audio_path.clone()));
    assert!(updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Open { .. }))));
    // Also verify tui.json persisted last_open_dir.
    let tui_after = load_tui_config(&h.data_dir).config;
    assert_eq!(tui_after.last_open_dir.as_deref(), audio_path.parent());
    h.ctrl.handle(SessionCommand::ClosePlayer);

    let scan1 = h.ctrl.store().scan_sessions(false);
    assert_eq!(scan1.summaries.len(), 1);
    assert!(scan1.summaries[0].external);
    assert!(!scan1.summaries[0].missing_media);
    let sid = scan1.summaries[0].id.clone();
    assert!(!h
        .sessions_dir
        .join(&sid.0)
        .join("external_clip.wav")
        .exists());

    // Open same file again -> reuses existing session.
    h.clock.advance_ms(5_000);
    h.ctrl.handle(SessionCommand::OpenFile(audio_path.clone()));
    h.ctrl.handle(SessionCommand::ClosePlayer);
    let scan2 = h.ctrl.store().scan_sessions(false);
    assert_eq!(scan2.summaries.len(), 1);
    assert_eq!(scan2.summaries[0].id, sid);

    // Delete original external file -> summary marks missing_media=true and opening emits Error.
    fs::remove_file(&audio_path).unwrap();
    let scan3 = h.ctrl.store().scan_sessions(false);
    assert!(scan3.summaries[0].missing_media);
    let err_updates = h.ctrl.handle(SessionCommand::OpenSession(sid));
    assert!(err_updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Error(_))));
}

#[test]
fn s8_startup_recovery_probes_wav_and_flac_and_skips_corrupt_with_single_notice() {
    let dir = TempDir::new("s8");
    let sessions_dir = dir.path().join("sessions");
    let store = SessionStore::new(&sessions_dir, kst());

    // Session 1: incomplete FLAC part on disk (duration = 4_000 ms).
    let mut m_flac = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), Some("Crashed FLAC"))
        .unwrap();
    let flac_bytes = build_minimal_flac_header(48_000, 1, 4_000);
    fs::write(
        store.session_dir(&m_flac.id).join("part-001.flac"),
        &flac_bytes,
    )
    .unwrap();
    m_flac.parts.push(PartRecord {
        index: 1,
        file: "part-001.flac".to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Flac),
        sample_rate: 0,
        channels: 1,
        duration_ms: 0,
        started_at: Timestamp::from_millis(BASE_TS_MS),
        complete: false,
        mic: None,
    });
    store.save_manifest(&m_flac).unwrap();

    // Session 2: incomplete WAV part whose data chunk size is 0 (unfinalized crash), with 2s of audio.
    let mut m_wav = store
        .create_session(
            Timestamp::from_millis(BASE_TS_MS + 1_000),
            Some("Crashed WAV"),
        )
        .unwrap();
    let mut wav_bytes = build_minimal_wav_header(16_000, 1, 2_000);
    // Simulate unfinalized header by zeroing data chunk size (bytes 40..44).
    wav_bytes[40..44].copy_from_slice(&0u32.to_le_bytes());
    let wav_path = store.session_dir(&m_wav.id).join("part-001.wav");
    fs::write(&wav_path, &wav_bytes).unwrap();
    assert_eq!(probe_audio_file(&wav_path).unwrap().duration_ms, 2_000);
    m_wav.parts.push(PartRecord {
        index: 1,
        file: "part-001.wav".to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Wav),
        sample_rate: 0,
        channels: 1,
        duration_ms: 0,
        started_at: Timestamp::from_millis(BASE_TS_MS + 1_000),
        complete: false,
        mic: None,
    });
    store.save_manifest(&m_wav).unwrap();

    // Add 1 valid line + 2 corrupt lines to m_wav transcript.jsonl.
    let valid_line = TranscriptLine {
        sentence: 1,
        pos: AudioPos {
            part: 1,
            offset_ms: 100,
        },
        end_ms: Some(500),
        at: Timestamp::from_millis(BASE_TS_MS),
        source: "Valid".to_string(),
        translation: None,
        speaker: None,
        lang: None,
        speaker_label: None,
    };
    store
        .append_transcript_line(&m_wav.id, &valid_line)
        .unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(store.session_dir(&m_wav.id).join("transcript.jsonl"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"{broken1\nnot-json\n"))
        .unwrap();

    // Session 3: corrupt session.json + user file that must NEVER be deleted.
    let broken_dir = sessions_dir.join("20261125-205959");
    fs::create_dir_all(&broken_dir).unwrap();
    fs::write(broken_dir.join("session.json"), "{corrupt json").unwrap();
    fs::write(broken_dir.join("part-001.flac"), b"precious audio").unwrap();

    // Initialize controller -> triggers startup recovery.
    let mut cfg = SessionControllerConfig::new(&sessions_dir);
    cfg.utc_offset = kst();
    let ctrl = SessionController::new(
        cfg,
        Box::new(FakeRecorder::new()),
        Box::new(FakePlayer::new()),
        Arc::new(FakeEngineGate::new()),
        Arc::new(ManualClock::from_millis(BASE_TS_MS + 5_000)),
    );

    // Recovered durations persisted and user files untouched.
    let recovered_flac = ctrl.store().load_manifest(&m_flac.id).unwrap();
    assert_eq!(recovered_flac.parts[0].duration_ms, 4_000);
    assert_eq!(recovered_flac.parts[0].sample_rate, 48_000);
    assert!(recovered_flac.parts[0].complete);

    let recovered_wav = ctrl.store().load_manifest(&m_wav.id).unwrap();
    assert_eq!(recovered_wav.parts[0].duration_ms, 2_000);
    assert_eq!(recovered_wav.parts[0].sample_rate, 16_000);
    assert!(recovered_wav.parts[0].complete);

    // Broken folder's user files must still exist untouched.
    assert!(broken_dir.join("session.json").is_file());
    assert!(broken_dir.join("part-001.flac").is_file());

    // Snapshot contains the 2 valid sessions and exactly 1 Notice for corrupt files/lines.
    let snap = ctrl.snapshot();
    let notice_count = snap
        .iter()
        .filter(|u| matches!(u, SessionUpdate::Notice(_)))
        .count();
    assert_eq!(notice_count, 1);
    let list = snap
        .iter()
        .find_map(|u| match u {
            SessionUpdate::List(l) => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(list.len(), 2);
}

#[test]
fn s9_tui_config_defaults_unknown_keys_and_corrupt_fallback() {
    let dir = TempDir::new("s9");

    // Missing file -> defaults with 0 notices.
    let missing = load_tui_config(dir.path());
    assert_eq!(missing.config, TuiConfig::default());
    assert!(missing.notices.is_empty());
    assert_eq!(missing.config.record_source, CaptureSource::SystemOutput);
    assert_eq!(missing.config.record_channels, 1);
    assert_eq!(missing.config.caption_latency_ms, 1_500);
    assert_eq!(missing.config.default_mode, WorkMode::Translate);

    // Unknown keys ignored; valid fields parsed.
    let parsed = parse_tui_config_str(
        r#"{
            "record_source": "microphone",
            "record_channels": 2,
            "caption_latency_ms": 900,
            "default_mode": "transcribe",
            "unknown_future_key": [1, 2, 3]
        }"#,
    );
    assert!(parsed.notices.is_empty());
    assert_eq!(parsed.config.record_source, CaptureSource::Microphone);
    assert_eq!(parsed.config.record_channels, 2);
    assert_eq!(parsed.config.caption_latency_ms, 900);
    assert_eq!(parsed.config.default_mode, WorkMode::Transcribe);

    // Invalid per-field values fall back individually with notices.
    let bad_fields = parse_tui_config_str(
        r#"{
            "record_source": "invalid-src",
            "record_channels": 5,
            "default_mode": "bogus",
            "caption_latency_ms": 800
        }"#,
    );
    assert_eq!(bad_fields.notices.len(), 3);
    assert_eq!(bad_fields.config.record_source, CaptureSource::SystemOutput);
    assert_eq!(bad_fields.config.record_channels, 1);
    assert_eq!(bad_fields.config.default_mode, WorkMode::Translate);
    assert_eq!(bad_fields.config.caption_latency_ms, 800);

    // Corrupt JSON -> full default + 1 notice.
    let corrupt = parse_tui_config_str("{not valid json");
    assert_eq!(corrupt.config, TuiConfig::default());
    assert_eq!(corrupt.notices.len(), 1);

    // Save & reload roundtrip.
    save_tui_config(dir.path(), &parsed.config).unwrap();
    let reloaded = load_tui_config(dir.path());
    assert_eq!(reloaded.config, parsed.config);
    assert!(reloaded.notices.is_empty());
}

#[test]
fn s10_privacy_no_transcript_text_or_user_paths_in_errors_or_logs() {
    let dir = TempDir::new("s10");
    let secret_user_dir = dir
        .path()
        .join("Users")
        .join("PrivateAlice")
        .join("sessions");
    let store = SessionStore::new(&secret_user_dir, kst());

    // Error display must never expose the user path.
    let err = store
        .load_manifest(&SessionId("missing".to_string()))
        .unwrap_err();
    assert!(!err.to_string().contains("PrivateAlice"));

    // Invalid JSON in transcript.jsonl containing private text must not leak into error or notice.
    let m = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), None)
        .unwrap();
    fs::write(
        store.session_dir(&m.id).join("transcript.jsonl"),
        "PRIVATE_CONVERSATION_SECRET_XYZ not json\n",
    )
    .unwrap();
    let scan = store.scan_sessions(false);
    let notice = scan.notice.unwrap();
    assert!(!notice.contains("PRIVATE_CONVERSATION_SECRET_XYZ"));
    assert!(!notice.contains("PrivateAlice"));
}

// ============================================================================
// 4.2 Control Rules (C-1 ~ C-10)
// ============================================================================

#[test]
fn c1_gate_sync_on_mode_and_following_session() {
    let mut h = Harness::new("c1");
    assert!(h.gate.captions());
    assert!(h.gate.translation());

    h.ctrl.handle(SessionCommand::SetMode(WorkMode::Transcribe));
    assert!(h.gate.captions());
    assert!(!h.gate.translation());

    h.ctrl.handle(SessionCommand::SetMode(WorkMode::RecordOnly));
    assert!(!h.gate.captions());
    assert!(!h.gate.translation());

    h.ctrl.handle(SessionCommand::SetMode(WorkMode::Translate));
    assert!(h.gate.captions());
    assert!(h.gate.translation());
}

#[test]
fn c2_mutual_exclusion_recording_vs_playback() {
    let mut h = Harness::new("c2");
    // Create a recorded session first.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let id = SessionId("20261125-210000".to_string());
    h.recorder.set_elapsed_ms(1_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // Open in player -> ToggleRecording refused with exact notice.
    h.ctrl.handle(SessionCommand::OpenSession(id.clone()));
    let rec_attempt = h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(rec_attempt.iter().any(|u| matches!(
        u,
        SessionUpdate::Notice(msg) if msg == "Cannot record during playback"
    )));
    assert!(!h.recorder.is_recording());

    // Close player, start recording -> OpenSession & OpenFile refused with exact notice.
    h.ctrl.handle(SessionCommand::ClosePlayer);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let open_s = h.ctrl.handle(SessionCommand::OpenSession(id));
    assert!(open_s.iter().any(|u| matches!(
        u,
        SessionUpdate::Notice(msg) if msg == "Cannot play while recording"
    )));

    let ext = h._dir.path().join("dummy.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 1_000).unwrap();
    let open_f = h.ctrl.handle(SessionCommand::OpenFile(ext));
    assert!(open_f.iter().any(|u| matches!(
        u,
        SessionUpdate::Notice(msg) if msg == "Cannot play while recording"
    )));
}

#[test]
fn c3_toggle_recording_creates_session_and_reuses_active_session() {
    let mut h = Harness::new("c3");
    // First start -> creates new session part-001.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(2_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // Second start without NewSession -> reuses active session as part-002.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(h.ctrl.active_session(), Some(&sid));
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let manifest = h.ctrl.store().load_manifest(&sid).unwrap();
    assert_eq!(manifest.parts.len(), 2);
    assert_eq!(manifest.parts[0].file, "part-001.flac");
    assert_eq!(manifest.parts[1].file, "part-002.flac");
    assert_eq!(manifest.total_duration_ms(), 5_000);
}

#[test]
fn c4_new_session_rolls_over_while_recording_and_clears_when_idle() {
    let mut h = Harness::new("c4");
    // Start recording in session 1.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid1 = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(4_000);

    // NewSession while recording -> stops sid1 and immediately starts sid2.
    let updates = h.ctrl.handle(SessionCommand::NewSession);
    assert!(h.recorder.is_recording());
    let sid2 = h.ctrl.active_session().unwrap().clone();
    assert_ne!(sid1, sid2);
    assert!(updates.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active { session, part: 1, .. }) if session == &sid2
    )));

    // Stop sid2, then NewSession while idle -> clears active_session without starting.
    h.recorder.set_elapsed_ms(1_500);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(h.ctrl.active_session(), Some(&sid2));
    h.ctrl.handle(SessionCommand::NewSession);
    assert!(h.ctrl.active_session().is_none());
    assert!(!h.recorder.is_recording());
}

#[test]
fn c5_continue_session_appends_part_002_and_rejects_external() {
    let mut h = Harness::new("c5");
    // Create external session first and verify ContinueSession rejects it.
    let ext = h._dir.path().join("ext.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 1_000).unwrap();
    h.ctrl.handle(SessionCommand::OpenFile(ext));
    h.ctrl.handle(SessionCommand::ClosePlayer);
    let ext_id = h.ctrl.store().scan_sessions(false).summaries[0].id.clone();

    let reject = h.ctrl.handle(SessionCommand::ContinueSession(ext_id));
    assert!(reject.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert!(!h.recorder.is_recording());

    // Create a recorded session, clear active_session, then ContinueSession(id) -> part-002.
    h.clock.advance_ms(2_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let rec_id = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(5_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    h.ctrl.handle(SessionCommand::NewSession); // clears active_session

    h.ctrl
        .handle(SessionCommand::ContinueSession(rec_id.clone()));
    assert!(h.recorder.is_recording());
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let m = h.ctrl.store().load_manifest(&rec_id).unwrap();
    assert_eq!(m.parts.len(), 2);
    assert_eq!(m.parts[1].index, 2);
    assert_eq!(m.parts[1].file, "part-002.flac");
}

#[test]
fn c6_transcript_tap_latency_offset_failed_pending_flush_and_ignores_other_updates() {
    let mut h = Harness::new("c6");
    // Idle: all updates ignored.
    assert!(h
        .ctrl
        .on_ui_update(&entry_upsert(
            0, // spoken before sentence 1
            BASE_TS_MS,
            "Ignored",
            None,
            EntryState::Done
        ))
        .is_empty());

    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();

    // Non-EntryUpsert updates are ignored even while recording.
    assert!(h
        .ctrl
        .on_ui_update(&UiUpdate::HistoryLoaded(vec![]))
        .is_empty());
    assert!(h
        .ctrl
        .on_ui_update(&UiUpdate::Reply(ReplyState::Idle))
        .is_empty());
    assert!(h
        .ctrl
        .on_ui_update(&UiUpdate::Stats(StatsSnapshot::default()))
        .is_empty());
    assert!(h
        .ctrl
        .on_ui_update(&UiUpdate::Source(SourceStatus::Ready))
        .is_empty());
    assert!(h
        .ctrl
        .on_ui_update(&UiUpdate::Notice("hi".to_string()))
        .is_empty());

    // Sentence 1: first seen at 1000ms (clamped to 0 after subtracting 1500ms latency).
    h.recorder.set_elapsed_ms(1_000);
    assert!(h
        .ctrl
        .on_ui_update(&entry_upsert(
            1,
            BASE_TS_MS + 1_000,
            "Hello",
            None,
            EntryState::Open
        ))
        .is_empty());
    h.recorder.set_elapsed_ms(3_000);
    let u1 = h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Hello world",
        Some("안녕 세상"),
        EntryState::Done,
    ));
    assert_eq!(u1.len(), 1);
    match &u1[0] {
        SessionUpdate::TranscriptUpsert(line) => {
            assert_eq!(
                line.pos,
                AudioPos {
                    part: 1,
                    offset_ms: 0
                }
            );
            assert_eq!(line.end_ms, Some(3_000));
            assert_eq!(line.translation.as_deref(), Some("안녕 세상"));
        }
        other => panic!("unexpected update: {other:?}"),
    }

    // Sentence 2: first seen at 5000ms -> start = 3500ms; becomes Failed -> translation must be None.
    h.recorder.set_elapsed_ms(5_000);
    h.ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 5_000,
        "Failed sentence",
        Some("stale"),
        EntryState::Failed,
    ));

    // Sentence 3: still Open when recording stops -> flushed with text so far.
    h.recorder.set_elapsed_ms(8_000);
    h.ctrl.on_ui_update(&entry_upsert(
        3,
        BASE_TS_MS + 8_000,
        "Still open at stop",
        None,
        EntryState::Open,
    ));
    h.recorder.set_elapsed_ms(9_000);
    let stop_updates = h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(stop_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 3 && l.source == "Still open at stop"
    )));

    let loaded = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[1].pos.offset_ms, 3_500);
    assert_eq!(loaded[1].translation, None);
    assert_eq!(loaded[2].pos.offset_ms, 6_500);
    assert_eq!(loaded[2].end_ms, Some(9_000));
}

#[test]
fn c7_playback_controls_multipart_advance_seek_to_line_and_live_transcribing() {
    let mut h = Harness::new("c7");

    // Build a 2-part session with 1 line in part 1 and 1 line in part 2.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Part one line",
        Some("파트1"),
        EntryState::Done,
    ));
    h.recorder.set_elapsed_ms(10_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    h.ctrl.handle(SessionCommand::ToggleRecording);
    h.recorder.set_elapsed_ms(4_000);
    h.ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 14_000,
        "Part two line",
        Some("파트2"),
        EntryState::Done,
    ));
    h.recorder.set_elapsed_ms(20_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // Open session: paused, duration = 30s, transcript has 2 lines, live_transcribing = false.
    let open_updates = h.ctrl.handle(SessionCommand::OpenSession(sid.clone()));
    assert!(open_updates.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            duration_ms: Some(30_000),
            playing: false,
            live_transcribing: false,
            ..
        })
    )));

    // SeekToLine(1) switches to part-002.flac at offset 2_500 (cumulative 12_500).
    let seek_line = h.ctrl.handle(SessionCommand::SeekToLine(1));
    assert!(seek_line.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 12_500,
            current_line: Some(1),
            ..
        })
    )));
    assert!(h.player.current_path().unwrap().ends_with("part-002.flac"));

    // SeekTo(0) goes back to part-001.flac, PlayPause starts playback.
    h.ctrl.handle(SessionCommand::SeekTo(0));
    h.ctrl.handle(SessionCommand::PlayPause);
    assert!(h.ctrl.wants_tick());

    // SeekBy(+5000) moves to 5_000ms.
    let sb = h.ctrl.handle(SessionCommand::SeekBy(5_000));
    assert!(sb.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 5_000,
            current_line: Some(0),
            ..
        })
    )));

    // Part 1 finishes -> tick auto-advances to part-002.flac and continues playing.
    h.player.mark_finished();
    let adv = h.ctrl.tick();
    assert!(h.player.current_path().unwrap().ends_with("part-002.flac"));
    assert!(adv.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            playing: true,
            finished: false,
            ..
        })
    )));

    // Part 2 finishes -> tick marks finished=true at end (30_000ms).
    h.player.mark_finished();
    let end = h.ctrl.tick();
    assert!(end.iter().any(|u| matches!(
        u,
        SessionUpdate::Player(PlayerStatus::Open {
            position_ms: 30_000,
            playing: false,
            finished: true,
            ..
        })
    )));
    assert!(!h.ctrl.wants_tick());
    h.ctrl.handle(SessionCommand::ClosePlayer);

    // External file with NO transcript -> live_transcribing=true in Translate mode, saves on close.
    let ext = h._dir.path().join("live_test.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 10_000).unwrap();
    let ext_open = h.ctrl.handle(SessionCommand::OpenFile(ext));
    let ext_id = ext_open
        .iter()
        .find_map(|u| match u {
            SessionUpdate::Player(PlayerStatus::Open {
                session,
                live_transcribing,
                ..
            }) => {
                assert!(*live_transcribing);
                Some(session.clone())
            }
            _ => None,
        })
        .unwrap();
    h.ctrl.handle(SessionCommand::PlayPause);
    h.player.set_position_ms(4_000);
    h.ctrl.on_ui_update(&entry_upsert(
        10,
        BASE_TS_MS + 20_000,
        "Live transcribed external",
        Some("외부 파일 실시간 전사"),
        EntryState::Done,
    ));
    h.ctrl.handle(SessionCommand::ClosePlayer);

    let ext_txt =
        fs::read_to_string(h.sessions_dir.join(&ext_id.0).join("transcript.txt")).unwrap();
    assert!(ext_txt.contains("Live transcribed external"));
    assert!(ext_txt.contains("외부 파일 실시간 전사"));
}

#[test]
fn c8_current_line_tracking_across_boundaries_and_empty() {
    let manifest = SessionManifest {
        version: 1,
        id: SessionId("m".to_string()),
        name: "m".to_string(),
        created_at: Timestamp::from_millis(0),
        updated_at: Timestamp::from_millis(0),
        parts: vec![PartRecord {
            index: 1,
            file: "part-001.flac".to_string(),
            origin: PartOrigin::Recorded,
            codec: Some(AudioCodec::Flac),
            sample_rate: 48_000,
            channels: 1,
            duration_ms: 20_000,
            started_at: Timestamp::from_millis(0),
            complete: true,
            mic: None,
        }],
    };

    assert_eq!(current_line_index(&manifest, &[], 5_000), None);

    let lines = vec![
        TranscriptLine {
            sentence: 1,
            pos: AudioPos {
                part: 1,
                offset_ms: 1_000,
            },
            end_ms: None,
            at: Timestamp::from_millis(0),
            source: "a".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 2,
            pos: AudioPos {
                part: 1,
                offset_ms: 5_000,
            },
            end_ms: None,
            at: Timestamp::from_millis(0),
            source: "b".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 3,
            pos: AudioPos {
                part: 1,
                offset_ms: 10_000,
            },
            end_ms: None,
            at: Timestamp::from_millis(0),
            source: "c".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ];

    assert_eq!(current_line_index(&manifest, &lines, 999), None);
    assert_eq!(current_line_index(&manifest, &lines, 1_000), Some(0));
    assert_eq!(current_line_index(&manifest, &lines, 4_999), Some(0));
    assert_eq!(current_line_index(&manifest, &lines, 5_000), Some(1));
    assert_eq!(current_line_index(&manifest, &lines, 15_000), Some(2));
}

#[test]
fn c9_tick_throttling_wants_tick_and_failure_handling() {
    let mut h = Harness::new("c9");
    assert!(!h.ctrl.wants_tick());
    assert!(h.ctrl.tick().is_empty());

    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h.ctrl.wants_tick());

    // No change -> 0 updates.
    h.clock.advance_ms(300);
    assert!(h.ctrl.tick().is_empty());

    // Level changes within 100ms after emit -> throttled (4Hz max).
    h.recorder.set_level(Level {
        peak: 0.5,
        rms: 0.3,
    });
    let u = h.ctrl.tick();
    assert_eq!(u.len(), 1);

    h.clock.advance_ms(100);
    h.recorder.set_level(Level {
        peak: 0.9,
        rms: 0.6,
    });
    assert!(h.ctrl.tick().is_empty());

    // After >= 250ms -> emits updated level.
    h.clock.advance_ms(200);
    let u2 = h.ctrl.tick();
    assert_eq!(u2.len(), 1);

    // Player failure closes player cleanly and emits Error once.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.ctrl.handle(SessionCommand::OpenSession(sid));
    h.player
        .inject_failure(AudioError::new(AudioErrorKind::Backend, "device lost"));
    let fail = h.ctrl.tick();
    assert!(fail
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Closed))));
    assert_eq!(
        fail.iter()
            .filter(|u| matches!(u, SessionUpdate::Error(_)))
            .count(),
        1
    );
    assert!(h.ctrl.tick().is_empty());
}

#[test]
fn c10_shutdown_finalizes_recording_and_closes_player_without_panic() {
    let mut h = Harness::new("c10");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(3_500);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_500,
        "Shutdown sentence",
        Some("종료 문장"),
        EntryState::Open,
    ));

    let updates = h.ctrl.shutdown();
    assert!(!h.recorder.is_recording());
    assert!(updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Recording(RecordingStatus::Idle))));

    let m = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(m.parts[0].complete);
    assert_eq!(m.parts[0].duration_ms, 3_500);

    let txt = fs::read_to_string(h.sessions_dir.join(&sid.0).join("transcript.txt")).unwrap();
    assert!(txt.contains("Shutdown sentence"));

    // Calling shutdown again while idle must be a safe no-op.
    assert!(h.ctrl.shutdown().is_empty());
}

// ============================================================================
// Required W7 Scenarios (1 ~ 10)
// ============================================================================

#[test]
fn scenario_01_record_three_sentences_stop_verify_folder() {
    let mut h = Harness::new("scen01");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();

    let sentences = [
        (1, 2_000, "First sentence.", "첫 번째 문장."),
        (2, 5_000, "Second sentence.", "두 번째 문장."),
        (3, 9_000, "Third sentence.", "세 번째 문장."),
    ];
    for (id, elapsed, src, tr) in sentences {
        h.recorder.set_elapsed_ms(elapsed);
        h.ctrl.on_ui_update(&entry_upsert(
            id,
            BASE_TS_MS + elapsed as i64,
            src,
            Some(tr),
            EntryState::Done,
        ));
    }

    h.recorder.set_elapsed_ms(12_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let folder = h.sessions_dir.join(&sid.0);
    assert!(folder.join("session.json").is_file());
    assert!(folder.join("part-001.flac").is_file());
    assert!(folder.join("transcript.jsonl").is_file());
    assert!(folder.join("transcript.txt").is_file());

    let manifest = h.ctrl.store().load_manifest(&sid).unwrap();
    assert_eq!(manifest.parts.len(), 1);
    assert!(manifest.parts[0].complete);
    assert_eq!(manifest.parts[0].duration_ms, 12_000);

    let lines = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].pos.offset_ms, 500);
    assert_eq!(lines[1].pos.offset_ms, 3_500);
    assert_eq!(lines[2].pos.offset_ms, 7_500);

    let txt = fs::read_to_string(folder.join("transcript.txt")).unwrap();
    assert!(txt.contains("[00:00:00] First sentence.\n첫 번째 문장."));
    assert!(txt.contains("[00:00:03] Second sentence.\n두 번째 문장."));
    assert!(txt.contains("[00:00:07] Third sentence.\n세 번째 문장."));
}

#[test]
fn scenario_02_new_session_continues_recording_in_new_folder() {
    let mut h = Harness::new("scen02");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid1 = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(4_000);

    h.ctrl.handle(SessionCommand::NewSession);
    assert!(h.recorder.is_recording());
    let sid2 = h.ctrl.active_session().unwrap().clone();
    assert_ne!(sid1, sid2);
    assert!(h.sessions_dir.join(&sid1.0).join("part-001.flac").is_file());
    assert!(h.sessions_dir.join(&sid2.0).join("part-001.flac").is_file());

    let m1 = h.ctrl.store().load_manifest(&sid1).unwrap();
    assert!(m1.parts[0].complete);
    assert_eq!(m1.parts[0].duration_ms, 4_000);

    let m2 = h.ctrl.store().load_manifest(&sid2).unwrap();
    assert!(!m2.parts[0].complete);
    assert_eq!(h.recorder.start_count(), 2);
    assert_eq!(h.recorder.stop_count(), 1);
}

#[test]
fn scenario_03_continue_session_creates_part_002_and_boundary_in_txt() {
    let mut h = Harness::new("scen03");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Part 1 hello",
        Some("파트 1 안녕"),
        EntryState::Done,
    ));
    h.recorder.set_elapsed_ms(10_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    h.ctrl.handle(SessionCommand::NewSession); // clear active session
    h.ctrl.handle(SessionCommand::ContinueSession(sid.clone()));
    h.recorder.set_elapsed_ms(4_000);
    h.ctrl.on_ui_update(&entry_upsert(
        2,
        BASE_TS_MS + 14_000,
        "Part 2 continued",
        Some("파트 2 이어서"),
        EntryState::Done,
    ));
    h.recorder.set_elapsed_ms(8_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let folder = h.sessions_dir.join(&sid.0);
    assert!(folder.join("part-001.flac").is_file());
    assert!(folder.join("part-002.flac").is_file());

    let txt = fs::read_to_string(folder.join("transcript.txt")).unwrap();
    assert!(txt.contains("--- part 2 ---"));
    assert!(txt.contains("[00:00:12] Part 2 continued"));
}

#[test]
fn scenario_04_reject_record_during_playback_and_playback_during_record() {
    let mut h = Harness::new("scen04");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(2_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // Playing -> reject recording.
    h.ctrl.handle(SessionCommand::OpenSession(sid.clone()));
    let r1 = h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(r1.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert!(!h.recorder.is_recording());

    // Recording -> reject opening session.
    h.ctrl.handle(SessionCommand::ClosePlayer);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let r2 = h.ctrl.handle(SessionCommand::OpenSession(sid));
    assert!(r2.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert!(h.player.current_path().is_none());
}

#[test]
fn scenario_05_open_transcribed_session_disables_captions_close_restores() {
    let mut h = Harness::new("scen05");
    assert!(h.gate.captions());

    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(3_000);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 3_000,
        "Already transcribed",
        Some("이미 전사됨"),
        EntryState::Done,
    ));
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // Opening transcribed session turns gate.captions off.
    h.ctrl.handle(SessionCommand::OpenSession(sid));
    assert!(!h.gate.captions());
    assert!(h.gate.translation());

    // Closing player restores gate.captions to mode.captions() == true.
    h.ctrl.handle(SessionCommand::ClosePlayer);
    assert!(h.gate.captions());
}

#[test]
fn scenario_06_open_external_file_twice_creates_only_one_session() {
    let mut h = Harness::new("scen06");
    let ext = h._dir.path().join("podcast.flac");
    write_stub_audio_file(&ext, AudioCodec::Flac, 48_000, 1, 5_000).unwrap();

    h.ctrl.handle(SessionCommand::OpenFile(ext.clone()));
    h.ctrl.handle(SessionCommand::ClosePlayer);
    h.clock.advance_ms(3_000);
    h.ctrl.handle(SessionCommand::OpenFile(ext));
    h.ctrl.handle(SessionCommand::ClosePlayer);

    let list = h.ctrl.store().scan_sessions(false).summaries;
    assert_eq!(list.len(), 1);
    assert!(list[0].external);
}

#[test]
fn scenario_07_trash_moves_folder_without_deleting() {
    let mut h = Harness::new("scen07");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(1_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    h.ctrl.handle(SessionCommand::Trash(sid.clone()));
    assert!(!h.sessions_dir.join(&sid.0).exists());

    let trash_entries: Vec<PathBuf> = fs::read_dir(h.sessions_dir.join(".trash"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(trash_entries.len(), 1);
    assert!(trash_entries[0].join("session.json").is_file());
    assert!(trash_entries[0].join("part-001.flac").is_file());
}

#[test]
fn scenario_08_corrupt_manifest_and_jsonl_still_lists_valid_sessions() {
    let dir = TempDir::new("scen08");
    let sessions_dir = dir.path().join("sessions");
    let store = SessionStore::new(&sessions_dir, kst());

    // One valid session with a corrupt JSONL line alongside a valid line.
    let valid = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), Some("Healthy"))
        .unwrap();
    store
        .append_transcript_line(
            &valid.id,
            &TranscriptLine {
                sentence: 1,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 0,
                },
                end_ms: Some(1_000),
                at: Timestamp::from_millis(BASE_TS_MS),
                source: "OK".to_string(),
                translation: None,
                speaker: None,
                lang: None,
                speaker_label: None,
            },
        )
        .unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(store.session_dir(&valid.id).join("transcript.jsonl"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"corrupt line\n"))
        .unwrap();

    // One corrupt session.json folder.
    let bad = sessions_dir.join("20261125-205000");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("session.json"), "not json").unwrap();

    let mut cfg = SessionControllerConfig::new(&sessions_dir);
    cfg.utc_offset = kst();
    let mut ctrl = SessionController::new(
        cfg,
        Box::new(FakeRecorder::new()),
        Box::new(FakePlayer::new()),
        Arc::new(FakeEngineGate::new()),
        Arc::new(ManualClock::from_millis(BASE_TS_MS)),
    );

    let updates = ctrl.handle(SessionCommand::RefreshList);
    let list = updates
        .iter()
        .find_map(|u| match u {
            SessionUpdate::List(l) => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, valid.id);
    assert_eq!(list[0].lines, 1);
    assert_eq!(
        updates
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        1
    );
}

#[test]
fn scenario_09_mode_cycle_updates_engine_gate() {
    let mut h = Harness::new("scen09");
    // Initial: Translate -> captions=true, translation=true
    assert_eq!(h.ctrl.mode(), WorkMode::Translate);
    assert!(h.gate.captions());
    assert!(h.gate.translation());

    // Cycle -> Transcribe: captions=true, translation=false
    h.ctrl.handle(SessionCommand::CycleMode);
    assert_eq!(h.ctrl.mode(), WorkMode::Transcribe);
    assert!(h.gate.captions());
    assert!(!h.gate.translation());

    // Cycle -> RecordOnly: captions=false, translation=false
    h.ctrl.handle(SessionCommand::CycleMode);
    assert_eq!(h.ctrl.mode(), WorkMode::RecordOnly);
    assert!(!h.gate.captions());
    assert!(!h.gate.translation());

    // Cycle -> Translate: captions=true, translation=true
    h.ctrl.handle(SessionCommand::CycleMode);
    assert_eq!(h.ctrl.mode(), WorkMode::Translate);
    assert!(h.gate.captions());
    assert!(h.gate.translation());
}

#[test]
fn scenario_10_recorder_failure_finalizes_part_and_emits_error_once() {
    let mut h = Harness::new("scen10");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.recorder.set_elapsed_ms(6_000);
    h.ctrl.on_ui_update(&entry_upsert(
        1,
        BASE_TS_MS + 6_000,
        "Before disconnect",
        Some("연결 끊김 전"),
        EntryState::Open,
    ));

    h.recorder.inject_failure(AudioError::new(
        AudioErrorKind::NoDevice,
        "capture device removed",
    ));

    let updates = h.ctrl.tick();
    assert!(updates
        .iter()
        .any(|u| matches!(u, SessionUpdate::Recording(RecordingStatus::Idle))));
    assert_eq!(
        updates
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Error(_)))
            .count(),
        1
    );

    // Subsequent tick must not emit another error.
    assert!(h.ctrl.tick().is_empty());

    // Part is finalized in session.json and transcript.txt is written.
    let manifest = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(manifest.parts[0].complete);
    assert_eq!(manifest.parts[0].duration_ms, 6_000);
    let txt = fs::read_to_string(h.sessions_dir.join(&sid.0).join("transcript.txt")).unwrap();
    assert!(txt.contains("Before disconnect"));
}

#[test]
fn flac_unsupported_falls_back_to_wav_and_rename_updates_live_status() {
    let mut h = Harness::new("fallback_rename");
    h.recorder.set_unsupported_codec(AudioCodec::Flac);

    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h.recorder.is_recording());
    let sid = h.ctrl.active_session().unwrap().clone();
    assert!(h.sessions_dir.join(&sid.0).join("part-001.wav").is_file());

    let renamed = h.ctrl.handle(SessionCommand::Rename {
        id: sid.clone(),
        name: "Weekly team meeting".to_string(),
    });
    assert!(renamed.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active { name, .. }) if name == "Weekly team meeting"
    )));
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let m = h.ctrl.store().load_manifest(&sid).unwrap();
    assert_eq!(m.name, "Weekly team meeting");
    assert_eq!(m.parts[0].codec, Some(AudioCodec::Wav));
}

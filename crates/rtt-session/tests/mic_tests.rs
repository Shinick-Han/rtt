//! Unit and scenario tests for mic-plan section 3.3 & 4.3 (MS-1 ~ MS-14)
//! and all 13 required scenarios from docs/tasks/W7-mic.md.
//! All tests run in isolated temp directories with fake recorders/players/gates.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{EntryState, LogEntry, SentenceId, Speaker, Timestamp, UiUpdate};
use rtt_session::testing::{
    build_minimal_flac_header, build_minimal_wav_header, write_stub_audio_file, FakeEngineGate,
    FakePlayer, FakeRecorder,
};
use rtt_session::{
    format_transcript_txt, load_tui_config, parse_tui_config_str, MicTrackRecord, PartRecord,
    SessionController, SessionControllerConfig, SessionManifest, SessionStore, UtcOffset,
};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, CaptureSource, EngineGate, Level,
    MicCaptionMode, MicCaptionsState, MicMode, PartInfo, PartOrigin, PlayerStatus, Recorder,
    RecorderConfig, RecordingStatus, SessionBackend, SessionCommand, SessionId, SessionUpdate,
    SpeakerParams, TranscriptLine, WorkMode,
};
use rtt_testkit::ManualClock;

static MIC_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const BASE_TS_MS: i64 = 1_795_608_000_000;

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = MIC_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-mic-{label}-{}-{seq}",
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

fn entry_upsert_speaker(
    id: u64,
    at_ms: i64,
    source: &str,
    translation: Option<&str>,
    state: EntryState,
    speaker: Option<Speaker>,
) -> UiUpdate {
    UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(at_ms),
        source: source.to_string(),
        translation: translation.map(ToOwned::to_owned),
        state,
        speaker,
        lang: None,
        speaker_label: None,
    })
}

/// Wrapper around `FakeRecorder` that advances `clock` by `advance_on_start_ms` inside `start()`
/// so tests can deterministically verify non-zero `MicTrackRecord.offset_ms`.
struct ClockAdvancingRecorder {
    inner: FakeRecorder,
    clock: ManualClock,
    advance_on_start_ms: i64,
}

impl Recorder for ClockAdvancingRecorder {
    fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
        let res = self.inner.start(out_path, cfg);
        if res.is_ok() {
            self.clock.advance_ms(self.advance_on_start_ms);
        }
        res
    }
    fn is_recording(&self) -> bool {
        self.inner.is_recording()
    }
    fn elapsed_ms(&self) -> u64 {
        self.inner.elapsed_ms()
    }
    fn level(&self) -> Level {
        self.inner.level()
    }
    fn stop(&mut self) -> Result<PartInfo, AudioError> {
        self.inner.stop()
    }
    fn take_failure(&mut self) -> Option<AudioError> {
        self.inner.take_failure()
    }
}

struct MicHarness {
    dir: TempDir,
    sessions_dir: PathBuf,
    data_dir: PathBuf,
    sys_rec: FakeRecorder,
    mic_rec: FakeRecorder,
    player: FakePlayer,
    gate: FakeEngineGate,
    clock: ManualClock,
    ctrl: SessionController,
}

impl MicHarness {
    fn new(label: &str) -> Self {
        Self::with_options(label, |_| {}, true, 0)
    }

    fn with_options(
        label: &str,
        customize: impl FnOnce(&mut SessionControllerConfig),
        attach_mic: bool,
        sys_start_advance_ms: i64,
    ) -> Self {
        let dir = TempDir::new(label);
        let sessions_dir = dir.path().join("sessions");
        let data_dir = dir.path().join("data");
        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.data_dir = Some(data_dir.clone());
        cfg.utc_offset = kst();
        customize(&mut cfg);

        let sys_rec = FakeRecorder::new();
        let mic_rec = FakeRecorder::new();
        let player = FakePlayer::new();
        let gate = FakeEngineGate::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);

        let sys_box: Box<dyn Recorder> = if sys_start_advance_ms != 0 {
            Box::new(ClockAdvancingRecorder {
                inner: sys_rec.clone(),
                clock: clock.clone(),
                advance_on_start_ms: sys_start_advance_ms,
            })
        } else {
            Box::new(sys_rec.clone())
        };

        let mut ctrl = SessionController::new(
            cfg,
            sys_box,
            Box::new(player.clone()),
            Arc::new(gate.clone()),
            Arc::new(clock.clone()),
        );
        if attach_mic {
            ctrl = ctrl.with_mic_recorder(Box::new(mic_rec.clone()));
        }

        Self {
            dir,
            sessions_dir,
            data_dir,
            sys_rec,
            mic_rec,
            player,
            gate,
            clock,
            ctrl,
        }
    }
}

// ============================================================================
// Scenario 1 (MS-4, MS-5, MS-9): Dual-track recording, offset_ms, mic_level
// ============================================================================

#[test]
fn ms4_ms5_ms9_scen01_dual_track_record_stop_manifest_and_mic_level() {
    let mut h = MicHarness::with_options(
        "scen01",
        |cfg| {
            cfg.initial_mic = MicMode::Record;
        },
        true,
        7, // system start takes 7ms before mic start is called -> offset_ms == 7
    );

    let start_u = h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    assert!(h.sys_rec.is_recording());
    assert!(h.mic_rec.is_recording());
    assert_eq!(
        h.mic_rec.last_config().unwrap(),
        RecorderConfig {
            source: CaptureSource::Microphone,
            channels: 1,
            codec: AudioCodec::Flac,
        }
    );
    assert!(start_u.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            mic_level: Some(_),
            ..
        })
    )));

    // During recording, both tracks exist on disk and are complete: false in session.json.
    let sdir = h.sessions_dir.join(&sid.0);
    assert!(sdir.join("part-001.flac").is_file());
    assert!(sdir.join("part-001.mic.flac").is_file());
    let mid = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(!mid.parts[0].complete);
    let mid_mic = mid.parts[0].mic.as_ref().unwrap();
    assert!(!mid_mic.complete);
    assert_eq!(mid_mic.file, "part-001.mic.flac");
    assert_eq!(mid_mic.offset_ms, 7);

    // MS-9: mic level step change alone emits Recording update with updated mic_level.
    h.clock.advance_ms(300);
    h.mic_rec.set_level(Level {
        peak: 0.75,
        rms: 0.5,
    });
    let tick_u = h.ctrl.tick();
    assert!(tick_u.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            mic_level: Some(Level { peak, .. }),
            ..
        }) if (*peak - 0.75).abs() < 1e-6
    )));

    // Unchanged mic level does NOT emit redundant updates.
    h.clock.advance_ms(300);
    assert!(h.ctrl.tick().is_empty());

    // Stop recording -> both tracks finalized in session.json.
    h.sys_rec.set_elapsed_ms(5_000);
    h.mic_rec.set_elapsed_ms(4_993);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(!h.sys_rec.is_recording());
    assert!(!h.mic_rec.is_recording());

    let done = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(done.parts[0].complete);
    assert_eq!(done.parts[0].duration_ms, 5_000);
    let done_mic = done.parts[0].mic.as_ref().unwrap();
    assert!(done_mic.complete);
    assert_eq!(done_mic.duration_ms, 4_993);
    assert_eq!(done_mic.sample_rate, 48_000);
    assert_eq!(done_mic.channels, 1);
    assert_eq!(done_mic.offset_ms, 7);
}

// ============================================================================
// Scenario 2 (MS-3, MS-4): Mic start failure & missing mic recorder continue system
// ============================================================================

#[test]
fn ms3_ms4_scen02_mic_start_failure_and_missing_mic_recorder_continue_system() {
    // (a) Mic recorder fails on start -> system continues, mic omitted, Error emitted once.
    let mut h1 =
        MicHarness::with_options("scen02a", |cfg| cfg.initial_mic = MicMode::Record, true, 0);
    h1.mic_rec.fail_next_start(AudioError::new(
        AudioErrorKind::NoDevice,
        "no microphone found",
    ));
    let u1 = h1.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h1.sys_rec.is_recording());
    assert!(!h1.mic_rec.is_recording());
    let errs1: Vec<&str> = u1
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Error(m) => Some(m.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errs1.len(), 1);
    assert!(errs1[0].starts_with("Could not record mic:"));
    assert!(u1.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            mic_level: None,
            ..
        })
    )));
    let sid1 = h1.ctrl.active_session().unwrap().clone();
    let raw1 = fs::read_to_string(h1.sessions_dir.join(&sid1.0).join("session.json")).unwrap();
    assert!(!raw1.contains("\"mic\""));
    h1.ctrl.handle(SessionCommand::ToggleRecording);

    // (b) No mic recorder attached (`with_mic_recorder` not called) -> same graceful fallback.
    let mut h2 =
        MicHarness::with_options("scen02b", |cfg| cfg.initial_mic = MicMode::Record, false, 0);
    let u2 = h2.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h2.sys_rec.is_recording());
    let errs2: Vec<&str> = u2
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Error(m) => Some(m.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errs2.len(), 1);
    assert!(errs2[0].starts_with("Could not record mic:"));
    let sid2 = h2.ctrl.active_session().unwrap().clone();
    assert!(h2.ctrl.store().load_manifest(&sid2).unwrap().parts[0]
        .mic
        .is_none());
    h2.ctrl.handle(SessionCommand::ToggleRecording);
}

// ============================================================================
// Scenario 3 (MS-5): Mic-only failure finalizes mic & keeps system recording
// ============================================================================

#[test]
fn ms5_scen03_mic_only_failure_finalizes_mic_and_keeps_system_recording() {
    let mut h =
        MicHarness::with_options("scen03", |cfg| cfg.initial_mic = MicMode::Record, true, 0);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();

    h.sys_rec.set_elapsed_ms(3_000);
    h.mic_rec.set_elapsed_ms(3_000);
    h.mic_rec.inject_failure(AudioError::new(
        AudioErrorKind::NoDevice,
        "headset mic unplugged",
    ));

    let tick_u = h.ctrl.tick();
    assert!(h.sys_rec.is_recording(), "system recording must keep going");
    let errs: Vec<&str> = tick_u
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Error(m) => Some(m.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].starts_with("Mic recording stopped:"));
    assert!(tick_u.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            mic_level: None,
            ..
        })
    )));

    // Mic track is finalized in manifest while system part is still open.
    let m_mid = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(!m_mid.parts[0].complete);
    let mic_mid = m_mid.parts[0].mic.as_ref().unwrap();
    assert!(mic_mid.complete);
    assert_eq!(mic_mid.duration_ms, 3_000);

    // Subsequent tick must not repeat the error.
    h.clock.advance_ms(300);
    assert!(!h
        .ctrl
        .tick()
        .iter()
        .any(|u| matches!(u, SessionUpdate::Error(_))));

    // Stop system recording at 6s.
    h.sys_rec.set_elapsed_ms(6_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let m_end = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(m_end.parts[0].complete);
    assert_eq!(m_end.parts[0].duration_ms, 6_000);
    assert_eq!(m_end.parts[0].mic.as_ref().unwrap().duration_ms, 3_000);

    // Also verify: if system recorder dies while both are recording, mic recorder stops too!
    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h.sys_rec.is_recording());
    assert!(h.mic_rec.is_recording());
    h.sys_rec.set_elapsed_ms(2_000);
    h.mic_rec.set_elapsed_ms(2_000);
    h.sys_rec
        .inject_failure(AudioError::new(AudioErrorKind::Backend, "loopback lost"));
    h.ctrl.tick();
    assert!(!h.sys_rec.is_recording());
    assert!(!h.mic_rec.is_recording());
    let m_after_sys_fail = h.ctrl.store().load_manifest(&sid).unwrap();
    assert!(m_after_sys_fail.parts[1].complete);
    assert!(m_after_sys_fail.parts[1].mic.as_ref().unwrap().complete);
}

// ============================================================================
// Scenario 4 (MS-6): Mic mode change during recording splits only when records() changes
// ============================================================================

#[test]
fn ms6_scen04_mic_mode_change_during_recording_splits_only_when_records_changes() {
    let mut h = MicHarness::new("scen04");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    assert!(!h.mic_rec.is_recording());
    h.sys_rec.set_elapsed_ms(2_000);

    // Off -> Record (records() changes false -> true): splits to part 2 + Notice.
    let u_rec = h.ctrl.handle(SessionCommand::SetMic(MicMode::Record));
    assert!(h.sys_rec.is_recording());
    assert!(h.mic_rec.is_recording());
    assert!(u_rec.iter().any(|u| matches!(
        u,
        SessionUpdate::Notice(m) if m == "Mic settings changed; recording continues in a new part"
    )));
    assert!(u_rec.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            session,
            part: 2,
            mic_level: Some(_),
            ..
        }) if session == &sid
    )));

    // Record -> Transcribe (records() stays true): does NOT split part!
    h.sys_rec.set_elapsed_ms(3_000);
    h.mic_rec.set_elapsed_ms(3_000);
    let u_tr = h.ctrl.handle(SessionCommand::SetMic(MicMode::Transcribe));
    assert!(!u_tr.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    assert_eq!(h.sys_rec.start_count(), 2);
    assert_eq!(h.mic_rec.start_count(), 1);

    // Transcribe -> Off (records() changes true -> false): splits to part 3 without mic + Notice.
    let u_off = h.ctrl.handle(SessionCommand::SetMic(MicMode::Off));
    assert!(h.sys_rec.is_recording());
    assert!(!h.mic_rec.is_recording());
    assert!(u_off.iter().any(|u| matches!(
        u,
        SessionUpdate::Notice(m) if m == "Mic settings changed; recording continues in a new part"
    )));
    assert!(u_off.iter().any(|u| matches!(
        u,
        SessionUpdate::Recording(RecordingStatus::Active {
            session,
            part: 3,
            mic_level: None,
            ..
        }) if session == &sid
    )));

    h.sys_rec.set_elapsed_ms(1_000);
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let m = h.ctrl.store().load_manifest(&sid).unwrap();
    assert_eq!(m.parts.len(), 3);
    assert!(m.parts[0].mic.is_none());
    assert!(m.parts[1].mic.is_some());
    assert!(m.parts[2].mic.is_none());
}

// ============================================================================
// Scenario 5 (MS-4): record_source = Microphone skips mic track with Notice once
// ============================================================================

#[test]
fn ms4_scen05_primary_record_source_microphone_skips_mic_track_with_single_notice() {
    let mut h = MicHarness::with_options(
        "scen05",
        |cfg| {
            cfg.record_source = CaptureSource::Microphone;
            cfg.initial_mic = MicMode::Record;
        },
        true,
        0,
    );

    let u1 = h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h.sys_rec.is_recording());
    assert!(!h.mic_rec.is_recording());
    assert_eq!(
        u1.iter()
            .filter(|u| matches!(
                u,
                SessionUpdate::Notice(m)
                    if m == "Main recording already uses the mic, so no separate mic track is recorded."
            ))
            .count(),
        1
    );
    let sid = h.ctrl.active_session().unwrap().clone();
    h.ctrl.handle(SessionCommand::ToggleRecording);
    assert!(h.ctrl.store().load_manifest(&sid).unwrap().parts[0]
        .mic
        .is_none());

    // Second recording does not spam the notice again.
    let u2 = h.ctrl.handle(SessionCommand::ToggleRecording);
    assert_eq!(
        u2.iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        0
    );
    h.ctrl.handle(SessionCommand::ToggleRecording);
}

// ============================================================================
// Scenario 6 (MS-1, MS-2): Exhaustive gate table WorkMode x MicMode x Player
// ============================================================================

#[test]
fn ms1_ms2_scen06_gate_truth_table_work_mode_x_mic_mode_x_player_open() {
    let mut h = MicHarness::new("scen06");
    let ext = h.dir.path().join("gate_clip.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 2_000).unwrap();

    let work_modes = [
        WorkMode::Translate,
        WorkMode::Transcribe,
        WorkMode::RecordOnly,
    ];
    let mic_modes = [
        MicMode::Off,
        MicMode::Record,
        MicMode::Transcribe,
        MicMode::Room,
    ];

    // 1. Player closed.
    for wm in work_modes {
        h.ctrl.handle(SessionCommand::SetMode(wm));
        for mm in mic_modes {
            h.ctrl.handle(SessionCommand::SetMic(mm));
            assert_eq!(
                h.gate.captions(),
                wm.captions(),
                "closed wm={wm:?} mm={mm:?}"
            );
            assert_eq!(
                h.gate.translation(),
                wm.translation(),
                "closed wm={wm:?} mm={mm:?}"
            );
            assert_eq!(
                h.gate.mic_captions(),
                mm.captions() && wm.captions(),
                "closed wm={wm:?} mm={mm:?}"
            );
        }
    }

    // 2. Player open (even on an untranscribed external file -> mic_captions MUST be false!).
    h.ctrl.handle(SessionCommand::SetMode(WorkMode::Translate));
    h.ctrl.handle(SessionCommand::SetMic(MicMode::Transcribe));
    assert!(h.gate.mic_captions());

    h.ctrl.handle(SessionCommand::OpenFile(ext));
    for wm in work_modes {
        h.ctrl.handle(SessionCommand::SetMode(wm));
        for mm in mic_modes {
            h.ctrl.handle(SessionCommand::SetMic(mm));
            assert!(
                !h.gate.mic_captions(),
                "mic_captions must be false while player is open (wm={wm:?}, mm={mm:?})"
            );
        }
    }

    // 3. Closing player restores mic_captions when Translate + Transcribe.
    h.ctrl.handle(SessionCommand::SetMode(WorkMode::Translate));
    h.ctrl.handle(SessionCommand::SetMic(MicMode::Transcribe));
    assert!(!h.gate.mic_captions());
    h.ctrl.handle(SessionCommand::ClosePlayer);
    assert!(h.gate.mic_captions());
}

// ============================================================================
// Scenario 7 (MS-10): Mic update, MicCaptionsState changes, Failed Error once, Pending wants_tick
// ============================================================================

#[test]
fn ms10_scen07_mic_update_state_transitions_failed_error_once_and_pending_wants_tick() {
    let mut h = MicHarness::new("scen07");

    // snapshot() includes Mic.
    let snap = h.ctrl.snapshot();
    assert!(snap.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Off,
            captions: MicCaptionsState::Off
        }
    )));
    assert!(!h.ctrl.wants_tick());

    // CycleMic: Off -> Record (captions=Off, wants_tick=false).
    let c1 = h.ctrl.handle(SessionCommand::CycleMic);
    assert!(c1.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Record,
            captions: MicCaptionsState::Off
        }
    )));
    assert!(!h.ctrl.wants_tick());

    // CycleMic: Record -> Transcribe (captions=Pending, wants_tick=true!).
    let c2 = h.ctrl.handle(SessionCommand::CycleMic);
    assert!(c2.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Transcribe,
            captions: MicCaptionsState::Pending
        }
    )));
    assert!(h.ctrl.wants_tick());

    // Gate transitions Pending -> On: tick emits Mic(On) and wants_tick becomes false.
    h.gate.set_mic_captions_state(MicCaptionsState::On);
    let t_on = h.ctrl.tick();
    assert!(t_on.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Transcribe,
            captions: MicCaptionsState::On
        }
    )));
    assert!(!h.ctrl.wants_tick());

    // Gate transitions On -> Failed(reason): tick emits Mic(Failed) + Error ONCE.
    h.gate
        .set_mic_captions_state(MicCaptionsState::Failed("permission denied".to_string()));
    let t_fail = h.ctrl.tick();
    assert!(t_fail.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Transcribe,
            captions: MicCaptionsState::Failed(r)
        } if r == "permission denied"
    )));
    assert_eq!(
        t_fail
            .iter()
            .filter(|u| matches!(
                u,
                SessionUpdate::Error(m) if m == "Could not turn on mic transcription: permission denied"
            ))
            .count(),
        1
    );
    assert!(!h.ctrl.wants_tick());

    // Next tick does NOT repeat Error or Mic.
    assert!(h.ctrl.tick().is_empty());

    // CycleMic: Transcribe -> Room -> Off.
    let c3 = h.ctrl.handle(SessionCommand::CycleMic);
    assert!(c3.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Room,
            ..
        }
    )));
    let c4 = h.ctrl.handle(SessionCommand::CycleMic);
    assert!(c4.iter().any(|u| matches!(
        u,
        SessionUpdate::Mic {
            mode: MicMode::Off,
            captions: MicCaptionsState::Off
        }
    )));
}

// ============================================================================
// Scenario 8 (MS-7): transcript.jsonl speaker copy & speaker-only update re-appends
// ============================================================================

#[test]
fn ms7_scen08_transcript_jsonl_speaker_copy_and_speaker_only_update() {
    let mut h = MicHarness::new("scen08");
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();

    h.sys_rec.set_elapsed_ms(2_000);
    h.ctrl.on_ui_update(&entry_upsert_speaker(
        1,
        BASE_TS_MS + 2_000,
        "I finished the game.",
        None,
        EntryState::Done,
        Some(Speaker::Unknown),
    ));

    // Same engine ID, identical text, ONLY speaker changed -> must re-append!
    h.sys_rec.set_elapsed_ms(2_500);
    let u2 = h.ctrl.on_ui_update(&entry_upsert_speaker(
        1,
        BASE_TS_MS + 2_500,
        "I finished the game.",
        None,
        EntryState::Done,
        Some(Speaker::Me),
    ));
    assert!(matches!(
        &u2[0],
        SessionUpdate::TranscriptUpsert(l) if l.sentence == 1 && l.speaker == Some(Speaker::Me)
    ));

    h.ctrl.handle(SessionCommand::ToggleRecording);

    let raw = fs::read_to_string(h.sessions_dir.join(&sid.0).join("transcript.jsonl")).unwrap();
    let raw_lines: Vec<&str> = raw.lines().collect();
    assert_eq!(raw_lines.len(), 2);
    assert!(raw_lines[0].contains("\"speaker\":\"unknown\""));
    assert!(raw_lines[1].contains("\"speaker\":\"me\""));

    let loaded = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].speaker, Some(Speaker::Me));
}

// ============================================================================
// Scenario 9 (MS-11): transcript.txt speaker prefixes vs byte-identical without speaker
// ============================================================================

#[test]
fn ms11_scen09_transcript_txt_speaker_prefixes_and_byte_identical_without_speaker() {
    let manifest = SessionManifest {
        version: 1,
        id: SessionId("20261125-210000".to_string()),
        name: "Dialog".to_string(),
        created_at: Timestamp::from_millis(BASE_TS_MS),
        updated_at: Timestamp::from_millis(BASE_TS_MS),
        parts: vec![PartRecord {
            index: 1,
            file: "part-001.flac".to_string(),
            origin: PartOrigin::Recorded,
            codec: Some(AudioCodec::Flac),
            sample_rate: 48_000,
            channels: 1,
            duration_ms: 20_000,
            started_at: Timestamp::from_millis(BASE_TS_MS),
            complete: true,
            mic: None,
        }],
    };

    // 1. With speakers (including a None line mixed in).
    let with_speakers = vec![
        TranscriptLine {
            sentence: 1,
            pos: AudioPos {
                part: 1,
                offset_ms: 1_000,
            },
            end_ms: Some(2_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "How was your weekend?".to_string(),
            translation: Some("주말 어땠어?".to_string()),
            speaker: Some(Speaker::Them),
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 2,
            pos: AudioPos {
                part: 1,
                offset_ms: 4_000,
            },
            end_ms: Some(5_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "It was great.".to_string(),
            translation: None,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 3,
            pos: AudioPos {
                part: 1,
                offset_ms: 7_000,
            },
            end_ms: Some(8_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "Maybe?".to_string(),
            translation: Some("아마도?".to_string()),
            speaker: Some(Speaker::Unknown),
            lang: None,
            speaker_label: None,
        },
        TranscriptLine {
            sentence: 4,
            pos: AudioPos {
                part: 1,
                offset_ms: 10_000,
            },
            end_ms: Some(11_000),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: "Unattributed line.".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ];
    let txt_with = format_transcript_txt(&manifest, &with_speakers);
    let expected_with = "\
[00:00:01] Them: How was your weekend?
주말 어땠어?

[00:00:04] Me: It was great.

[00:00:07] Unknown: Maybe?
아마도?

[00:00:10] Unattributed line.
";
    assert_eq!(txt_with, expected_with);

    // 2. Without any speakers -> byte-for-byte identical to pre-mic format.
    let without_speakers = vec![TranscriptLine {
        sentence: 1,
        pos: AudioPos {
            part: 1,
            offset_ms: 5_000,
        },
        end_ms: Some(8_000),
        at: Timestamp::from_millis(BASE_TS_MS),
        source: "Plain English.".to_string(),
        translation: Some("일반 번역.".to_string()),
        speaker: None,
        lang: None,
        speaker_label: None,
    }];
    let txt_plain = format_transcript_txt(&manifest, &without_speakers);
    assert_eq!(txt_plain, "[00:00:05] Plain English.\n일반 번역.\n");
}

// ============================================================================
// Scenario 10 (MS-8): Dual-track playback load_tracks, offset, fallback + Notice once
// ============================================================================

#[test]
fn ms8_scen10_dual_track_playback_load_tracks_offset_fallback_and_part_switch() {
    let mut h = MicHarness::with_options(
        "scen10",
        |cfg| cfg.initial_mic = MicMode::Record,
        true,
        12, // offset_ms = 12
    );

    // Record 2 parts, each with system + mic track and 1 sentence.
    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.sys_rec.set_elapsed_ms(3_000);
    h.ctrl.on_ui_update(&entry_upsert_speaker(
        1,
        BASE_TS_MS + 3_000,
        "Part 1 line",
        None,
        EntryState::Done,
        Some(Speaker::Them),
    ));
    h.sys_rec.set_elapsed_ms(10_000);
    h.mic_rec.set_elapsed_ms(9_988);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    h.ctrl.handle(SessionCommand::ToggleRecording);
    h.sys_rec.set_elapsed_ms(4_000);
    h.ctrl.on_ui_update(&entry_upsert_speaker(
        2,
        BASE_TS_MS + 14_000,
        "Part 2 line",
        None,
        EntryState::Done,
        Some(Speaker::Me),
    ));
    h.sys_rec.set_elapsed_ms(8_000);
    h.mic_rec.set_elapsed_ms(7_988);
    h.ctrl.handle(SessionCommand::ToggleRecording);

    // 1. OpenSession loads part 1 with load_tracks([sys, mic(offset=12)]).
    let open_u = h.ctrl.handle(SessionCommand::OpenSession(sid.clone()));
    assert!(!open_u.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));
    let calls1 = h.player.loaded_tracks_calls();
    assert_eq!(calls1.len(), 1);
    assert_eq!(calls1[0].len(), 2);
    assert!(calls1[0][0].path.ends_with("part-001.flac"));
    assert_eq!(calls1[0][0].offset_ms, 0);
    assert!(calls1[0][1].path.ends_with("part-001.mic.flac"));
    assert_eq!(calls1[0][1].offset_ms, 12);

    // 2. SeekToLine(1) switches to part 2 using load_tracks with part-002 + part-002.mic.
    h.ctrl.handle(SessionCommand::SeekToLine(1));
    let calls2 = h.player.loaded_tracks_calls();
    assert_eq!(calls2.len(), 2);
    assert!(calls2[1][0].path.ends_with("part-002.flac"));
    assert!(calls2[1][1].path.ends_with("part-002.mic.flac"));
    assert_eq!(calls2[1][1].offset_ms, 12);

    // 3. Auto-advance from part 1 -> part 2 also calls load_tracks.
    h.ctrl.handle(SessionCommand::SeekTo(0));
    h.ctrl.handle(SessionCommand::PlayPause);
    h.player.mark_finished();
    h.clock.advance_ms(300);
    h.ctrl.tick();
    let calls3 = h.player.loaded_tracks_calls();
    assert_eq!(calls3.len(), 4); // open(p1), seek_to_line(p2), seek_to(0 -> p1), auto-advance(p2)
    assert!(calls3[3][0].path.ends_with("part-002.flac"));
    assert!(calls3[3][1].path.ends_with("part-002.mic.flac"));
    h.ctrl.handle(SessionCommand::ClosePlayer);

    // 4. Delete both mic files -> opening falls back to load(sys) with Notice ONCE across part switches!
    let sdir = h.sessions_dir.join(&sid.0);
    fs::remove_file(sdir.join("part-001.mic.flac")).unwrap();
    fs::remove_file(sdir.join("part-002.mic.flac")).unwrap();
    let open_fb = h.ctrl.handle(SessionCommand::OpenSession(sid.clone()));
    assert!(open_fb
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Open { .. }))));
    assert_eq!(
        open_fb
            .iter()
            .filter(|u| matches!(
                u,
                SessionUpdate::Notice(m) if m == "Could not open mic track; playing system audio only."
            ))
            .count(),
        1
    );
    // Switching to part 2 (whose mic file is ALSO missing) must NOT repeat the notice!
    let seek_fb = h.ctrl.handle(SessionCommand::SeekToLine(1));
    assert_eq!(
        seek_fb
            .iter()
            .filter(|u| matches!(u, SessionUpdate::Notice(_)))
            .count(),
        0
    );
    h.ctrl.handle(SessionCommand::ClosePlayer);

    // 5. Restore part-001.mic.flac, force load_tracks error -> falls back to load(sys) + Notice once.
    write_stub_audio_file(
        &sdir.join("part-001.mic.flac"),
        AudioCodec::Flac,
        48_000,
        1,
        9_988,
    )
    .unwrap();
    h.player
        .fail_next_load_tracks(AudioError::new(AudioErrorKind::Unsupported, "mix error"));
    let err_fb = h.ctrl.handle(SessionCommand::OpenSession(sid));
    assert!(err_fb
        .iter()
        .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Open { .. }))));
    assert_eq!(
        err_fb
            .iter()
            .filter(|u| matches!(
                u,
                SessionUpdate::Notice(m) if m == "Could not open mic track; playing system audio only."
            ))
            .count(),
        1
    );
}

// ============================================================================
// Scenario 11 (MS-13): Recovery of part-NNN.mic.* numbering & complete:false mic track
// ============================================================================

#[test]
fn ms13_scen11_recovery_part_number_includes_mic_files_and_incomplete_mic_track() {
    let dir = TempDir::new("scen11");
    let sessions_dir = dir.path().join("sessions");
    let store = SessionStore::new(&sessions_dir, kst());

    let mut manifest = store
        .create_session(Timestamp::from_millis(BASE_TS_MS), Some("Crash Mic"))
        .unwrap();
    let sdir = store.session_dir(&manifest.id);

    // Incomplete system FLAC (3_000ms) + incomplete mic WAV with unfinalized header (2_500ms).
    fs::write(
        sdir.join("part-001.flac"),
        build_minimal_flac_header(48_000, 1, 3_000),
    )
    .unwrap();
    let mut mic_wav = build_minimal_wav_header(16_000, 1, 2_500);
    mic_wav[40..44].copy_from_slice(&0u32.to_le_bytes()); // simulate crash
    fs::write(sdir.join("part-001.mic.wav"), &mic_wav).unwrap();

    // Also plant an untracked `part-003.mic.flac` on disk!
    fs::write(sdir.join("part-003.mic.flac"), b"orphan mic").unwrap();

    manifest.parts.push(PartRecord {
        index: 1,
        file: "part-001.flac".to_string(),
        origin: PartOrigin::Recorded,
        codec: Some(AudioCodec::Flac),
        sample_rate: 0,
        channels: 1,
        duration_ms: 0,
        started_at: Timestamp::from_millis(BASE_TS_MS),
        complete: false,
        mic: Some(MicTrackRecord {
            file: "part-001.mic.wav".to_string(),
            codec: AudioCodec::Wav,
            sample_rate: 0,
            channels: 1,
            duration_ms: 0,
            offset_ms: 5,
            complete: false,
        }),
    });
    store.save_manifest(&manifest).unwrap();

    // Startup recovery fills BOTH system and mic durations and marks both complete: true.
    let mut cfg = SessionControllerConfig::new(&sessions_dir);
    cfg.utc_offset = kst();
    cfg.initial_mic = MicMode::Record;
    let sys_rec = FakeRecorder::new();
    let mic_rec = FakeRecorder::new();
    let mut ctrl = SessionController::new(
        cfg,
        Box::new(sys_rec),
        Box::new(FakePlayer::new()),
        Arc::new(FakeEngineGate::new()),
        Arc::new(ManualClock::from_millis(BASE_TS_MS + 10_000)),
    )
    .with_mic_recorder(Box::new(mic_rec));

    let recovered = ctrl.store().load_manifest(&manifest.id).unwrap();
    assert!(recovered.parts[0].complete);
    assert_eq!(recovered.parts[0].duration_ms, 3_000);
    let rec_mic = recovered.parts[0].mic.as_ref().unwrap();
    assert!(rec_mic.complete);
    assert_eq!(rec_mic.duration_ms, 2_500);
    assert_eq!(rec_mic.sample_rate, 16_000);

    // Continuing this session MUST choose part-004 (respecting orphan part-003.mic.flac)!
    ctrl.handle(SessionCommand::ContinueSession(manifest.id.clone()));
    ctrl.handle(SessionCommand::ToggleRecording);
    let after = ctrl.store().load_manifest(&manifest.id).unwrap();
    assert_eq!(after.parts.len(), 2);
    assert_eq!(after.parts[1].index, 4);
    assert_eq!(after.parts[1].file, "part-004.flac");
    assert_eq!(
        after.parts[1].mic.as_ref().unwrap().file,
        "part-004.mic.flac"
    );
    assert_eq!(
        fs::read(sdir.join("part-003.mic.flac")).unwrap(),
        b"orphan mic"
    );
}

// ============================================================================
// Scenario 12 (MS-12): tui.json default_mic & speaker valid + invalid (lag_max <= lag_min)
// ============================================================================

#[test]
fn ms12_scen12_tui_json_default_mic_and_speaker_valid_and_corrupt_fields() {
    // 1. Valid default_mic + partial speaker object.
    let ok = parse_tui_config_str(
        r#"{
            "default_mic": "transcribe",
            "speaker": {
                "floor_margin_db": 15.0,
                "lag_min_ms": 400,
                "lag_max_ms": 2000,
                "translate_me": true,
                "unknown_nested": 123
            }
        }"#,
    );
    assert!(ok.notices.is_empty());
    assert_eq!(ok.config.default_mic, MicMode::Transcribe);
    assert_eq!(ok.config.speaker.floor_margin_db, 15.0);
    assert_eq!(
        ok.config.speaker.abs_floor_db,
        SpeakerParams::default().abs_floor_db
    );
    assert_eq!(ok.config.speaker.lag_min_ms, 400);
    assert_eq!(ok.config.speaker.lag_max_ms, 2_000);
    assert!(ok.config.speaker.translate_me);

    // 2. Invalid default_mic + invalid dominance + lag_max_ms <= lag_min_ms -> per-key fallback + Notices.
    let bad = parse_tui_config_str(
        r#"{
            "default_mic": "invalid-mic",
            "speaker": {
                "floor_margin_db": 10.0,
                "dominance": -1.0,
                "lag_min_ms": 1500,
                "lag_max_ms": 1500,
                "translate_me": true
            }
        }"#,
    );
    assert_eq!(bad.config.default_mic, MicMode::Off);
    assert_eq!(bad.config.speaker.floor_margin_db, 10.0);
    assert_eq!(
        bad.config.speaker.dominance,
        SpeakerParams::default().dominance
    );
    assert_eq!(
        bad.config.speaker.lag_min_ms,
        SpeakerParams::default().lag_min_ms
    );
    assert_eq!(
        bad.config.speaker.lag_max_ms,
        SpeakerParams::default().lag_max_ms
    );
    assert!(bad.config.speaker.translate_me);
    assert_eq!(bad.notices.len(), 3);

    // 3. CycleMic (F9) must NOT write to tui.json!
    let mut h = MicHarness::new("scen12_nowrite");
    h.ctrl.handle(SessionCommand::CycleMic);
    h.ctrl.handle(SessionCommand::CycleMic);
    assert!(!h.data_dir.join("tui.json").exists());
    assert_eq!(
        load_tui_config(&h.data_dir).config.default_mic,
        MicMode::Off
    );
}

// ============================================================================
// Scenario 13 (MS-14): Mic Off omits mic/speaker keys; external has no mic
// ============================================================================

#[test]
fn ms14_scen13_mic_off_omits_mic_and_speaker_keys_and_external_has_no_mic() {
    let mut h = MicHarness::new("scen13");
    assert_eq!(h.ctrl.mic_mode(), MicMode::Off);

    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.sys_rec.set_elapsed_ms(2_000);
    h.ctrl.on_ui_update(&entry_upsert_speaker(
        1,
        BASE_TS_MS + 2_000,
        "No mic here.",
        Some("마이크 없음."),
        EntryState::Done,
        None,
    ));
    h.ctrl.handle(SessionCommand::ToggleRecording);

    let sdir = h.sessions_dir.join(&sid.0);
    let session_json = fs::read_to_string(sdir.join("session.json")).unwrap();
    let transcript_jsonl = fs::read_to_string(sdir.join("transcript.jsonl")).unwrap();
    assert!(!session_json.contains("\"mic\""));
    assert!(!transcript_jsonl.contains("\"speaker\""));
    assert!(!sdir.join("part-001.mic.flac").exists());

    // External file opened with MicMode::Transcribe still has no mic track and disables mic_captions.
    h.ctrl.handle(SessionCommand::SetMic(MicMode::Transcribe));
    let ext = h.dir.path().join("external_only.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 2_000).unwrap();
    h.ctrl.handle(SessionCommand::OpenFile(ext));
    assert!(!h.gate.mic_captions());
    assert!(h.player.loaded_tracks_calls().is_empty());
    h.ctrl.handle(SessionCommand::ClosePlayer);
    assert!(h.gate.mic_captions());
}

// ============================================================================
// M5: Room mic mode and recording transcript boundary
// ============================================================================

#[test]
fn m5_room_mode_reaches_the_gate_only_while_no_player_is_open() {
    let mut h = MicHarness::new("m5-room");
    for (mic, expected) in [
        (MicMode::Transcribe, MicCaptionMode::Solo),
        (MicMode::Room, MicCaptionMode::Room),
        (MicMode::Record, MicCaptionMode::Off),
        (MicMode::Room, MicCaptionMode::Room),
    ] {
        h.ctrl.handle(SessionCommand::SetMic(mic));
        assert_eq!(h.gate.mic_caption_mode(), expected, "{mic:?}");
    }
    h.ctrl.handle(SessionCommand::SetMode(WorkMode::RecordOnly));
    assert_eq!(h.gate.mic_caption_mode(), MicCaptionMode::Off);
    h.ctrl.handle(SessionCommand::SetMode(WorkMode::Translate));
    assert_eq!(h.gate.mic_caption_mode(), MicCaptionMode::Room);

    let ext = h.dir.path().join("clip.wav");
    write_stub_audio_file(&ext, AudioCodec::Wav, 16_000, 1, 2_000).unwrap();
    h.ctrl.handle(SessionCommand::OpenFile(ext));
    assert_eq!(h.gate.mic_caption_mode(), MicCaptionMode::Off);
    // Playing, then paused.
    for _ in 0..2 {
        h.ctrl.handle(SessionCommand::PlayPause);
        h.ctrl.handle(SessionCommand::SetMic(MicMode::Room));
        assert_eq!(h.gate.mic_caption_mode(), MicCaptionMode::Off);
    }
    h.ctrl.handle(SessionCommand::ClosePlayer);
    assert_eq!(h.gate.mic_caption_mode(), MicCaptionMode::Room);
}

#[test]
fn m5_recording_ignores_earlier_sentences_and_keeps_line_times_on_late_updates() {
    let mut h = MicHarness::new("m5-tap");
    let upsert = |id, text: &str, translation, state, label: Option<&str>| {
        UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(id),
            at: Timestamp::from_millis(BASE_TS_MS),
            source: text.to_string(),
            translation: Option::map(translation, str::to_string),
            state,
            speaker: None,
            lang: None,
            speaker_label: label.map(str::to_string),
        })
    };
    h.ctrl
        .on_ui_update(&upsert(5, "Before", None, EntryState::Done, None));
    // An in-progress sentence started before recording must still be recorded when it finishes.
    h.ctrl
        .on_ui_update(&upsert(6, "Mid", None, EntryState::Open, None));

    h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h.ctrl.active_session().unwrap().clone();
    h.sys_rec.set_elapsed_ms(3_000);
    // Late translation and a rename of a sentence finished before the recording.
    for label in [None, Some("Alice")] {
        assert!(h
            .ctrl
            .on_ui_update(&upsert(5, "Before", Some("tr"), EntryState::Done, label))
            .is_empty());
    }

    h.ctrl
        .on_ui_update(&upsert(6, "Inside", None, EntryState::Done, None));
    let first = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    h.sys_rec.set_elapsed_ms(9_000);
    h.ctrl.on_ui_update(&upsert(
        6,
        "Inside",
        Some("tr"),
        EntryState::Done,
        Some("Bob"),
    ));
    let late = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!((first.len(), late.len()), (1, 1));
    assert_eq!(
        (late[0].pos, late[0].end_ms),
        (first[0].pos, first[0].end_ms)
    );
    assert_eq!(late[0].end_ms, Some(3_000));
    assert_eq!(late[0].translation.as_deref(), Some("tr"));
    assert_eq!(late[0].speaker_label.as_deref(), Some("Bob"));

    // Speech resumes in the same sentence: it really ends later.
    h.ctrl
        .on_ui_update(&upsert(6, "Inside and", None, EntryState::Open, None));
    h.sys_rec.set_elapsed_ms(11_000);
    h.ctrl
        .on_ui_update(&upsert(6, "Inside and out", None, EntryState::Done, None));
    let grown = h.ctrl.store().load_transcript(&sid).unwrap().lines;
    assert_eq!(grown[0].pos, first[0].pos);
    assert_eq!(grown[0].end_ms, Some(11_000));
}

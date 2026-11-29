//! Single-threaded [`SessionController`] implementing [`SessionBackend`]
//! (rules C-1 ~ C-10, R1, R2, and mic-plan 4.3 MS-1 ~ MS-14).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rtt_core::{CaptionLocale, Clock, EntryState, Lang, LogEntry, Timestamp, UiUpdate};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, CaptionLocaleState, CaptureSource,
    EngineGate, LanguageStatus, Level, MediaInfo, MicCaptionsState, MicMode, PartOrigin, Player,
    PlayerStatus, Recorder, RecorderConfig, RecordingStatus, SessionBackend, SessionCommand,
    SessionId, SessionSummary, SessionUpdate, TrackSpec, TranscriptLine, WorkMode,
};
use time::UtcOffset;

use crate::config::{update_tui_config_key, TuiConfig, DEFAULT_CAPTION_LATENCY_MS};
use crate::media_probe::probe_audio_file;
use crate::storage::{
    effective_part_durations_from_lines, mic_part_filename, normalize_external_path, part_filename,
    upsert_transcript_line, MicTrackRecord, PartRecord, SessionManifest, SessionStore,
};

/// Minimum interval between periodic UI tick emissions (4 Hz max, C-9).
const TICK_MIN_INTERVAL_MS: i64 = 250;

/// Configuration for [`SessionController`].
#[derive(Debug, Clone)]
pub struct SessionControllerConfig {
    /// Root directory where session folders are stored.
    pub sessions_dir: PathBuf,
    /// Optional RTT data directory used to update `tui.json` (e.g. `last_open_dir`).
    pub data_dir: Option<PathBuf>,
    /// Audio capture source passed to [`Recorder::start`].
    pub record_source: CaptureSource,
    /// Recording channel count (`1` or `2`).
    pub record_channels: u16,
    /// Preferred recording codec (defaults to [`AudioCodec::Flac`]).
    pub record_codec: AudioCodec,
    /// Latency offset subtracted when stamping new sentence start positions (ms).
    pub caption_latency_ms: u64,
    /// Initial operating mode.
    pub initial_mode: WorkMode,
    /// Initial microphone mode (MS-1, MS-3).
    pub initial_mic: MicMode,
    /// Local UTC offset used to format `YYYYMMDD-HHMMSS` session directory names.
    pub utc_offset: UtcOffset,
    /// Caption locales with an installed speech pack, in `CaptionLocale::ALL` order.
    pub installed_caption_locales: Vec<CaptionLocale>,
    /// Initial translation and reply-gloss language.
    pub target_language: Lang,
}

impl SessionControllerConfig {
    /// Creates a configuration targeting `sessions_dir` with default settings and local UTC offset.
    #[must_use]
    pub fn new(sessions_dir: impl Into<PathBuf>) -> Self {
        Self {
            sessions_dir: sessions_dir.into(),
            data_dir: None,
            record_source: CaptureSource::SystemOutput,
            record_channels: 1,
            record_codec: AudioCodec::Flac,
            caption_latency_ms: DEFAULT_CAPTION_LATENCY_MS,
            initial_mode: WorkMode::Translate,
            initial_mic: MicMode::Off,
            utc_offset: crate::local_utc_offset(),
            installed_caption_locales: Vec::new(),
            target_language: Lang::Ko,
        }
    }

    /// Builds a [`SessionControllerConfig`] from a loaded [`TuiConfig`].
    #[must_use]
    pub fn from_tui_config(
        tui: &TuiConfig,
        user_profile: Option<&Path>,
        data_dir: PathBuf,
        utc_offset: UtcOffset,
    ) -> Self {
        let sessions_dir = tui.resolved_sessions_dir(user_profile, &data_dir);
        Self {
            sessions_dir,
            data_dir: Some(data_dir),
            record_source: tui.record_source,
            record_channels: if tui.record_channels == 2 { 2 } else { 1 },
            record_codec: AudioCodec::Flac,
            caption_latency_ms: tui.caption_latency_ms,
            initial_mode: tui.default_mode,
            initial_mic: tui.default_mic,
            utc_offset,
            installed_caption_locales: Vec::new(),
            target_language: tui.target_language,
        }
    }
}

/// Maps runtime engine sentence IDs to session-unique transcript line numbers (R1-1).
#[derive(Debug, Default)]
struct TranscriptTap {
    session_id: Option<SessionId>,
    next_line_no: u64,
    engine_to_line: HashMap<u64, u64>,
    seen_starts: HashMap<u64, AudioPos>,
    pending: BTreeMap<u64, LogEntry>,
}

impl TranscriptTap {
    fn begin_timeline(&mut self, store: &SessionStore, session_id: &SessionId) {
        self.engine_to_line.clear();
        self.seen_starts.clear();
        self.pending.clear();

        let disk_max = store
            .load_transcript(session_id)
            .ok()
            .and_then(|res| res.lines.iter().map(|l| l.sentence).max())
            .unwrap_or(0);
        let candidate = disk_max.saturating_add(1);
        if self.session_id.as_ref() == Some(session_id) {
            self.next_line_no = self.next_line_no.max(candidate);
        } else {
            self.session_id = Some(session_id.clone());
            self.next_line_no = candidate;
        }
    }

    fn clear_engine_map(&mut self) {
        self.engine_to_line.clear();
        self.seen_starts.clear();
        self.pending.clear();
    }

    fn line_no_for_engine_id(&mut self, engine_id: u64) -> u64 {
        if let Some(&existing) = self.engine_to_line.get(&engine_id) {
            return existing;
        }
        let assigned = self.next_line_no.max(1);
        self.next_line_no = assigned.saturating_add(1);
        self.engine_to_line.insert(engine_id, assigned);
        assigned
    }
}

#[derive(Debug)]
struct ActiveMicTrack {
    path: PathBuf,
    last_elapsed_ms: u64,
    last_emitted_level_bucket: (u8, u8),
}

struct AllocatedPartPaths {
    part_index: u32,
    codec: AudioCodec,
    file_name: String,
    part_path: PathBuf,
    mic_file_name: String,
    mic_path: PathBuf,
}

#[derive(Debug)]
struct ActiveRecording {
    manifest: SessionManifest,
    part_index: u32,
    part_path: PathBuf,
    mic: Option<ActiveMicTrack>,
    last_elapsed_ms: u64,
    last_emitted_sec: u64,
    last_emitted_level_bucket: (u8, u8),
    last_emit_at: Timestamp,
}

impl ActiveRecording {
    fn status(&self, elapsed_ms: u64, level: Level, mic_level: Option<Level>) -> RecordingStatus {
        RecordingStatus::Active {
            session: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            part: self.part_index,
            elapsed_ms,
            level,
            mic_level,
        }
    }
}

#[derive(Debug)]
struct OpenPlayer {
    manifest: SessionManifest,
    part_paths: Vec<PathBuf>,
    observed_part_durations: Vec<u64>,
    current_part_idx: usize,
    current_part_max_pos_ms: u64,
    total_duration_ms: Option<u64>,
    position_ms: u64,
    playing: bool,
    finished: bool,
    transcript: Vec<TranscriptLine>,
    had_transcript_on_open: bool,
    live_transcribing: bool,
    transcript_dirty: bool,
    mic_fallback_notified: bool,
    current_line: Option<usize>,
    last_emitted_sec: u64,
    last_emitted_playing: bool,
    last_emitted_finished: bool,
    last_emitted_line: Option<usize>,
    last_emit_at: Timestamp,
}

impl OpenPlayer {
    fn effective_part_durations(&self) -> Vec<u64> {
        let from_lines = effective_part_durations_from_lines(&self.manifest, &self.transcript);
        self.manifest
            .parts
            .iter()
            .enumerate()
            .map(|(idx, part)| {
                let line_dur = from_lines.get(idx).copied().unwrap_or(0);
                let obs_dur = self.observed_part_durations.get(idx).copied().unwrap_or(0);
                part.duration_ms.max(obs_dur).max(line_dur)
            })
            .collect()
    }

    fn part_base_ms(&self, part_idx: usize) -> u64 {
        let eff = self.effective_part_durations();
        eff.into_iter()
            .take(part_idx)
            .fold(0u64, u64::saturating_add)
    }

    fn current_part_number(&self) -> u32 {
        self.manifest
            .parts
            .get(self.current_part_idx)
            .map_or(1, |p| p.index)
    }

    fn recompute_total_duration(&mut self) {
        if !self.manifest.parts.is_empty() && self.manifest.parts.iter().all(|p| p.duration_ms > 0)
        {
            self.total_duration_ms = Some(self.manifest.total_duration_ms());
        } else {
            self.total_duration_ms = None;
        }
    }

    fn apply_loaded_media_info(
        &mut self,
        store: &SessionStore,
        clock: &dyn Clock,
        part_idx: usize,
        info: MediaInfo,
    ) -> bool {
        let mut changed = false;
        if let Some(part) = self.manifest.parts.get_mut(part_idx) {
            if part.duration_ms == 0 {
                if let Some(dur) = info.duration_ms.filter(|&d| d > 0) {
                    part.duration_ms = dur;
                    changed = true;
                }
            }
            if part.sample_rate == 0 && info.sample_rate > 0 {
                part.sample_rate = info.sample_rate;
                changed = true;
            }
            if part.channels == 0 && info.channels > 0 {
                part.channels = info.channels;
                changed = true;
            }
            if let Some(slot) = self.observed_part_durations.get_mut(part_idx) {
                *slot = (*slot).max(part.duration_ms);
            }
        }
        if changed {
            self.manifest.updated_at = clock.now();
            let _ = store.save_manifest(&self.manifest);
            self.recompute_total_duration();
        }
        changed
    }

    fn compute_current_line(&self, position_ms: u64) -> Option<usize> {
        let eff = self.effective_part_durations();
        current_line_index_with_durations(&self.manifest, &self.transcript, &eff, position_ms)
    }

    fn status(&self) -> PlayerStatus {
        PlayerStatus::Open {
            session: self.manifest.id.clone(),
            title: self.manifest.name.clone(),
            duration_ms: self.total_duration_ms,
            position_ms: self.position_ms,
            playing: self.playing,
            finished: self.finished,
            current_line: self.current_line,
            live_transcribing: self.live_transcribing,
        }
    }
}

/// Single-threaded session controller owning storage, recording, playback, and engine gating.
pub struct SessionController {
    cfg: SessionControllerConfig,
    store: SessionStore,
    recorder: Box<dyn Recorder>,
    mic_recorder: Option<Box<dyn Recorder>>,
    player: Box<dyn Player>,
    gate: Arc<dyn EngineGate>,
    clock: Arc<dyn Clock>,
    mode: WorkMode,
    mic_mode: MicMode,
    last_emitted_mic_mode: MicMode,
    last_emitted_mic_state: MicCaptionsState,
    last_emitted_caption_locale: CaptionLocaleState,
    last_emitted_target_language: Lang,
    active_session: Option<SessionId>,
    recording: Option<ActiveRecording>,
    player_state: Option<OpenPlayer>,
    tap: TranscriptTap,
    summaries: Vec<SessionSummary>,
    startup_notice: Option<String>,
    corrupt_notice_emitted: AtomicBool,
    flac_fallback_notified: bool,
    mic_primary_notice_emitted: bool,
}

impl SessionController {
    /// Creates a new [`SessionController`], runs S-8/R1-6/MS-13 startup recovery/scan, and syncs [`EngineGate`].
    #[must_use]
    pub fn new(
        cfg: SessionControllerConfig,
        recorder: Box<dyn Recorder>,
        player: Box<dyn Player>,
        gate: Arc<dyn EngineGate>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let store = SessionStore::new(cfg.sessions_dir.clone(), cfg.utc_offset);
        let scan = store.scan_sessions(true);
        let mode = cfg.initial_mode;
        let mic_mode = cfg.initial_mic;

        let mut ctrl = Self {
            cfg,
            store,
            recorder,
            mic_recorder: None,
            player,
            gate,
            clock,
            mode,
            mic_mode,
            last_emitted_mic_mode: mic_mode,
            last_emitted_mic_state: MicCaptionsState::Off,
            last_emitted_caption_locale: CaptionLocaleState::Unknown,
            last_emitted_target_language: Lang::Ko,
            active_session: None,
            recording: None,
            player_state: None,
            tap: TranscriptTap::default(),
            summaries: scan.summaries,
            startup_notice: scan.notice,
            corrupt_notice_emitted: AtomicBool::new(false),
            flac_fallback_notified: false,
            mic_primary_notice_emitted: false,
        };
        // S-L5: apply configured target language to gate on startup.
        ctrl.gate.set_target_language(ctrl.cfg.target_language);
        ctrl.sync_gate();
        ctrl.last_emitted_mic_state = ctrl.gate.mic_captions_state();
        ctrl.last_emitted_caption_locale = ctrl.gate.caption_locale_state();
        ctrl.last_emitted_target_language = ctrl.gate.target_language();
        ctrl
    }

    /// Attaches a microphone [`Recorder`] used for dual-track recording when [`MicMode::records`] is active (MS-3).
    #[must_use]
    pub fn with_mic_recorder(mut self, mic_recorder: Box<dyn Recorder>) -> Self {
        self.mic_recorder = Some(mic_recorder);
        self
    }

    /// Returns the underlying [`SessionStore`].
    #[must_use]
    pub fn store(&self) -> &SessionStore {
        &self.store
    }

    /// Returns the current [`WorkMode`].
    #[must_use]
    pub fn mode(&self) -> WorkMode {
        self.mode
    }

    /// Returns the current [`MicMode`].
    #[must_use]
    pub fn mic_mode(&self) -> MicMode {
        self.mic_mode
    }

    /// Returns the currently selected recording session ID, if any.
    #[must_use]
    pub fn active_session(&self) -> Option<&SessionId> {
        self.active_session.as_ref()
    }

    /// Returns the startup recovery notice, if any corrupt files were skipped during initialization.
    #[must_use]
    pub fn startup_notice(&self) -> Option<&str> {
        self.startup_notice.as_deref()
    }

    fn sync_gate(&self) {
        let following = self
            .player_state
            .as_ref()
            .is_some_and(|p| p.had_transcript_on_open);
        let player_closed = self.player_state.is_none();
        self.gate.set_captions(self.mode.captions() && !following);
        self.gate.set_translation(self.mode.translation());
        // MS-2: mic captions active only when mic.captions() && mode.captions() && player closed.
        self.gate
            .set_mic_captions(self.mic_mode.captions() && self.mode.captions() && player_closed);
    }

    fn poll_mic_captions_state(&mut self, force_emit: bool, updates: &mut Vec<SessionUpdate>) {
        let current = self.gate.mic_captions_state();
        if force_emit
            || self.mic_mode != self.last_emitted_mic_mode
            || current != self.last_emitted_mic_state
        {
            let prev = std::mem::replace(&mut self.last_emitted_mic_state, current.clone());
            self.last_emitted_mic_mode = self.mic_mode;
            updates.push(SessionUpdate::Mic {
                mode: self.mic_mode,
                captions: current.clone(),
            });
            if let MicCaptionsState::Failed(reason) = &current {
                if prev != current {
                    updates.push(SessionUpdate::Error(format!(
                        "Could not turn on mic transcription: {reason}"
                    )));
                }
            }
        }
        // S-L3: poll caption locale state alongside mic captions state; emit Languages only on change.
        self.poll_language_state(false, updates);
    }

    fn poll_language_state(&mut self, force_emit: bool, updates: &mut Vec<SessionUpdate>) {
        let caption = self.gate.caption_locale_state();
        let target = self.gate.target_language();
        if force_emit
            || caption != self.last_emitted_caption_locale
            || target != self.last_emitted_target_language
        {
            self.last_emitted_caption_locale = caption.clone();
            self.last_emitted_target_language = target;
            updates.push(SessionUpdate::Languages(LanguageStatus {
                caption,
                installed: self.cfg.installed_caption_locales.clone(),
                target,
            }));
        }
    }

    fn set_target_language(&mut self, lang: Lang) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        // S-L1: update gate, persist `target_language` to tui.json, emit Languages.
        self.gate.set_target_language(lang);
        if let Some(data_dir) = &self.cfg.data_dir {
            if let Err(err) = update_tui_config_key(
                data_dir,
                "target_language",
                serde_json::Value::String(lang.code().to_string()),
            ) {
                log::warn!("failed to persist target_language in tui.json: {err}");
            }
        }
        self.poll_language_state(true, &mut updates);
        self.poll_mic_captions_state(false, &mut updates);
        updates
    }

    fn set_caption_locale(&mut self, locale: CaptionLocale) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        // S-L2: reject uninstalled locale with Error only; do not touch gate.
        if !self.cfg.installed_caption_locales.contains(&locale) {
            updates.push(SessionUpdate::Error(format!(
                "{} speech language pack is not installed on this PC",
                locale.label()
            )));
            return updates;
        }
        self.gate.request_caption_locale(locale);
        self.poll_language_state(true, &mut updates);
        self.poll_mic_captions_state(false, &mut updates);
        updates
    }

    fn current_mic_level(&self, rec: &ActiveRecording) -> Option<Level> {
        if rec.mic.is_some() {
            self.mic_recorder.as_ref().map(|r| r.level())
        } else {
            None
        }
    }

    fn current_recording_status(&self) -> RecordingStatus {
        match &self.recording {
            Some(rec) => rec.status(
                self.recorder.elapsed_ms(),
                self.recorder.level(),
                self.current_mic_level(rec),
            ),
            None => RecordingStatus::Idle,
        }
    }

    fn current_player_status(&self) -> PlayerStatus {
        match &self.player_state {
            Some(p) => p.status(),
            None => PlayerStatus::Closed,
        }
    }

    fn refresh_summaries(&mut self) -> Option<String> {
        let scan = self.store.scan_sessions(false);
        self.summaries = scan.summaries;
        scan.notice
    }

    fn maybe_push_corrupt_notice(&self, notice: Option<String>, updates: &mut Vec<SessionUpdate>) {
        if let Some(msg) = notice {
            if !self.corrupt_notice_emitted.swap(true, Ordering::Relaxed) {
                updates.push(SessionUpdate::Notice(msg));
            }
        }
    }

    fn set_mode(&mut self, next_mode: WorkMode) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        let prev_captions = self.mode.captions();
        let next_captions = next_mode.captions();

        // R1-4: flush pending sentences BEFORE the timeline/captions disappear!
        let player_will_stop_live = self
            .player_state
            .as_ref()
            .is_some_and(|p| p.live_transcribing && !next_captions);
        let recording_loses_captions = self.recording.is_some() && prev_captions && !next_captions;

        if player_will_stop_live || recording_loses_captions {
            self.flush_pending_tap(&mut updates);
            self.tap.clear_engine_map();
        }

        self.mode = next_mode;

        let mut player_changed = false;
        let mut resume_player_tap_for: Option<SessionId> = None;
        if let Some(p) = &mut self.player_state {
            let new_live = !p.had_transcript_on_open && self.mode.captions();
            if !p.live_transcribing && new_live {
                resume_player_tap_for = Some(p.manifest.id.clone());
            }
            if p.live_transcribing != new_live {
                p.live_transcribing = new_live;
                player_changed = true;
            }
        }
        if let Some(sid) = resume_player_tap_for {
            self.tap.begin_timeline(&self.store, &sid);
        }

        self.sync_gate();
        updates.push(SessionUpdate::Mode(self.mode));
        if player_changed {
            updates.push(SessionUpdate::Player(self.current_player_status()));
        }
        self.poll_mic_captions_state(false, &mut updates);
        updates
    }

    fn set_mic(&mut self, next_mic: MicMode) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        let prev_records = self.mic_mode.records();
        let next_records = next_mic.records();

        self.mic_mode = next_mic;
        self.sync_gate();
        self.poll_mic_captions_state(true, &mut updates);

        // MS-6: if recording and `records()` changed, finalize current part and immediately
        // continue into the next part of the same session.
        if prev_records != next_records {
            if let Some(current_sid) = self.recording.as_ref().map(|r| r.manifest.id.clone()) {
                self.stop_recording(&mut updates);
                let prev_len = updates.len();
                if self.start_recording_into(Some(current_sid), &mut updates) {
                    let mut filtered = Vec::with_capacity(updates.len());
                    for (idx, u) in updates.into_iter().enumerate() {
                        if idx < prev_len
                            && matches!(
                                u,
                                SessionUpdate::Recording(RecordingStatus::Idle)
                                    | SessionUpdate::List(_)
                            )
                        {
                            continue;
                        }
                        filtered.push(u);
                    }
                    updates = filtered;
                    updates.push(SessionUpdate::Notice(
                        "Mic settings changed; recording continues in a new part".to_string(),
                    ));
                }
            }
        }

        updates
    }

    fn start_recording_into(
        &mut self,
        target_session: Option<SessionId>,
        updates: &mut Vec<SessionUpdate>,
    ) -> bool {
        let now = self.clock.now();
        let Some((mut manifest, session_dir)) =
            self.prepare_recording_manifest(target_session, now, updates)
        else {
            return false;
        };

        let want_mic_track = self.should_record_separate_mic_track(updates);

        // R1-11 & MS-13: next part index = max(manifest max index, max part-NNN.* / part-NNN.mic.* on disk) + 1.
        let initial_part_index = match self.store.next_part_index_safe(&manifest) {
            Ok(idx) => idx,
            Err(err) => {
                updates.push(SessionUpdate::Error(format!(
                    "Could not determine part number: {err}"
                )));
                return false;
            }
        };

        let channels = if self.cfg.record_channels == 2 { 2 } else { 1 };
        let mut paths = Self::allocate_recording_part_paths(
            &session_dir,
            initial_part_index,
            self.cfg.record_codec,
            want_mic_track,
        );

        // R1-11 & MS-4: persist complete: false for both tracks BEFORE calling recorder.start.
        if !self.persist_pending_part(
            &mut manifest,
            &paths,
            channels,
            want_mic_track,
            now,
            updates,
        ) {
            return false;
        }

        let Some((sys_start_ts, used_flac_fallback)) = self.start_system_recorder_with_fallback(
            &mut manifest,
            &session_dir,
            &mut paths,
            channels,
            want_mic_track,
            updates,
        ) else {
            return false;
        };

        // MS-3 & MS-4: start microphone track immediately after system track when enabled.
        let (active_mic, mic_start_error) = if want_mic_track {
            self.start_mic_track_for_recording(
                &mut manifest,
                paths.mic_path,
                paths.codec,
                sys_start_ts,
            )
        } else {
            (None, None)
        };

        let level = self.recorder.level();
        let elapsed_ms = self.recorder.elapsed_ms();
        let mic_level = if active_mic.is_some() {
            self.mic_recorder.as_ref().map(|r| r.level())
        } else {
            None
        };
        let active = ActiveRecording {
            manifest: manifest.clone(),
            part_index: paths.part_index,
            part_path: paths.part_path,
            mic: active_mic,
            last_elapsed_ms: elapsed_ms,
            last_emitted_sec: elapsed_ms / 1_000,
            last_emitted_level_bucket: level_bucket(level),
            last_emit_at: now,
        };
        let status = active.status(elapsed_ms, level, mic_level);
        self.recording = Some(active);
        self.tap.begin_timeline(&self.store, &manifest.id);

        let _ = self.refresh_summaries();
        updates.push(SessionUpdate::Recording(status));
        updates.push(SessionUpdate::List(self.summaries.clone()));
        if used_flac_fallback && !self.flac_fallback_notified {
            self.flac_fallback_notified = true;
            updates.push(SessionUpdate::Notice(
                "FLAC encoding is not supported; recording in WAV format.".to_string(),
            ));
        }
        if let Some(err_msg) = mic_start_error {
            updates.push(SessionUpdate::Error(err_msg));
        }
        true
    }

    fn prepare_recording_manifest(
        &mut self,
        target_session: Option<SessionId>,
        now: Timestamp,
        updates: &mut Vec<SessionUpdate>,
    ) -> Option<(SessionManifest, PathBuf)> {
        let manifest = match target_session {
            Some(id) => match self.store.load_manifest(&id) {
                Ok(m) if !m.is_external() => m,
                Ok(_) => {
                    updates.push(SessionUpdate::Notice(
                        "Cannot continue recording in an external file session.".to_string(),
                    ));
                    return None;
                }
                Err(_) => match self.store.create_session(now, None) {
                    Ok(m) => m,
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!(
                            "Could not create session: {err}"
                        )));
                        return None;
                    }
                },
            },
            None => match self.store.create_session(now, None) {
                Ok(m) => m,
                Err(err) => {
                    updates.push(SessionUpdate::Error(format!(
                        "Could not create session: {err}"
                    )));
                    return None;
                }
            },
        };

        // R1-13: keep session active even if recording start fails so 0-part sessions are reused.
        self.active_session = Some(manifest.id.clone());

        let session_dir = match self.store.validated_session_dir(&manifest.id) {
            Ok(d) => d,
            Err(err) => {
                updates.push(SessionUpdate::Error(format!("Session path error: {err}")));
                return None;
            }
        };

        Some((manifest, session_dir))
    }

    fn should_record_separate_mic_track(&mut self, updates: &mut Vec<SessionUpdate>) -> bool {
        // MS-4: determine whether a separate microphone track should be recorded.
        if !self.mic_mode.records() {
            return false;
        }
        if self.cfg.record_source == CaptureSource::Microphone {
            if !self.mic_primary_notice_emitted {
                self.mic_primary_notice_emitted = true;
                updates.push(SessionUpdate::Notice(
                    "Main recording already uses the mic, so no separate mic track is recorded."
                        .to_string(),
                ));
            }
            false
        } else {
            true
        }
    }

    fn allocate_recording_part_paths(
        session_dir: &Path,
        mut part_index: u32,
        codec: AudioCodec,
        want_mic_track: bool,
    ) -> AllocatedPartPaths {
        let mut file_name = part_filename(part_index, codec);
        let mut part_path = session_dir.join(&file_name);
        let mut mic_file_name = mic_part_filename(part_index, codec);
        let mut mic_path = session_dir.join(&mic_file_name);
        while part_path.exists() || (want_mic_track && mic_path.exists()) {
            part_index = part_index.saturating_add(1);
            file_name = part_filename(part_index, codec);
            part_path = session_dir.join(&file_name);
            mic_file_name = mic_part_filename(part_index, codec);
            mic_path = session_dir.join(&mic_file_name);
        }
        AllocatedPartPaths {
            part_index,
            codec,
            file_name,
            part_path,
            mic_file_name,
            mic_path,
        }
    }

    fn persist_pending_part(
        &self,
        manifest: &mut SessionManifest,
        paths: &AllocatedPartPaths,
        channels: u16,
        want_mic_track: bool,
        now: Timestamp,
        updates: &mut Vec<SessionUpdate>,
    ) -> bool {
        let initial_mic_record = want_mic_track.then(|| MicTrackRecord {
            file: paths.mic_file_name.clone(),
            codec: paths.codec,
            sample_rate: 0,
            channels: 1,
            duration_ms: 0,
            offset_ms: 0,
            complete: false,
        });
        manifest.parts.push(PartRecord {
            index: paths.part_index,
            file: paths.file_name.clone(),
            origin: PartOrigin::Recorded,
            codec: Some(paths.codec),
            sample_rate: 0,
            channels,
            duration_ms: 0,
            started_at: now,
            complete: false,
            mic: initial_mic_record,
        });
        manifest.updated_at = now;
        if let Err(err) = self.store.save_manifest(manifest) {
            log::warn!(
                "session {}: failed to save manifest before start: {err}",
                manifest.id.0
            );
            updates.push(SessionUpdate::Error(format!(
                "Could not save session: {err}"
            )));
            return false;
        }
        true
    }

    fn start_system_recorder_with_fallback(
        &mut self,
        manifest: &mut SessionManifest,
        session_dir: &Path,
        paths: &mut AllocatedPartPaths,
        channels: u16,
        want_mic_track: bool,
        updates: &mut Vec<SessionUpdate>,
    ) -> Option<(Timestamp, bool)> {
        let mut rec_cfg = RecorderConfig {
            source: self.cfg.record_source,
            channels,
            codec: paths.codec,
        };

        let mut used_flac_fallback = false;
        let orig_path = paths.part_path.clone();
        let mut sys_start_ts = self.clock.now();
        let start_res = match self.recorder.start(&paths.part_path, &rec_cfg) {
            Ok(()) => Ok(()),
            Err(err)
                if err.kind == AudioErrorKind::Unsupported && paths.codec == AudioCodec::Flac =>
            {
                used_flac_fallback = true;
                *paths = Self::allocate_recording_part_paths(
                    session_dir,
                    paths.part_index,
                    AudioCodec::Wav,
                    want_mic_track,
                );
                rec_cfg.codec = paths.codec;
                if let Some(last) = manifest.parts.last_mut() {
                    last.index = paths.part_index;
                    last.file = paths.file_name.clone();
                    last.codec = Some(paths.codec);
                    if let Some(mic) = &mut last.mic {
                        mic.file = paths.mic_file_name.clone();
                        mic.codec = paths.codec;
                    }
                }
                manifest.updated_at = self.clock.now();
                let _ = self.store.save_manifest(manifest);
                sys_start_ts = self.clock.now();
                self.recorder.start(&paths.part_path, &rec_cfg)
            }
            Err(err) => Err(err),
        };

        if let Err(err) = start_res {
            log::warn!(
                "session {}: recorder.start failed ({:?})",
                manifest.id.0,
                err.kind
            );
            // R1-11: if start failed and no audio file was created, remove the pending part entry.
            if !paths.part_path.exists() && !orig_path.exists() {
                manifest.parts.pop();
                manifest.updated_at = self.clock.now();
                let _ = self.store.save_manifest(manifest);
            }
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
            updates.push(SessionUpdate::Error(format!(
                "Could not start recording: {err}"
            )));
            return None;
        }

        Some((sys_start_ts, used_flac_fallback))
    }

    fn start_mic_track_for_recording(
        &mut self,
        manifest: &mut SessionManifest,
        mic_path: PathBuf,
        codec: AudioCodec,
        sys_start_ts: Timestamp,
    ) -> (Option<ActiveMicTrack>, Option<String>) {
        let mic_start_ts = self.clock.now();
        let offset_ms = mic_start_ts
            .as_millis()
            .saturating_sub(sys_start_ts.as_millis());
        let mic_cfg = RecorderConfig {
            source: CaptureSource::Microphone,
            channels: 1,
            codec,
        };
        let mic_res = match self.mic_recorder.as_mut() {
            Some(mic_rec) => mic_rec.start(&mic_path, &mic_cfg),
            None => Err(AudioError::new(
                AudioErrorKind::NoDevice,
                "no mic recorder available",
            )),
        };
        match mic_res {
            Ok(()) => {
                if let Some(last) = manifest.parts.last_mut() {
                    if let Some(mic) = &mut last.mic {
                        mic.offset_ms = offset_ms;
                    }
                }
                manifest.updated_at = mic_start_ts;
                let _ = self.store.save_manifest(manifest);
                let mic_lvl = self
                    .mic_recorder
                    .as_ref()
                    .map_or_else(Level::default, |r| r.level());
                (
                    Some(ActiveMicTrack {
                        path: mic_path,
                        last_elapsed_ms: 0,
                        last_emitted_level_bucket: level_bucket(mic_lvl),
                    }),
                    None,
                )
            }
            Err(err) => {
                log::warn!(
                    "session {}: mic recorder.start failed ({:?})",
                    manifest.id.0,
                    err.kind
                );
                if let Some(last) = manifest.parts.last_mut() {
                    last.mic = None;
                }
                manifest.updated_at = self.clock.now();
                let _ = self.store.save_manifest(manifest);
                (None, Some(format!("Could not record mic: {}", err.message)))
            }
        }
    }

    fn stop_active_mic_track(
        &mut self,
        manifest: &mut SessionManifest,
        part_index: u32,
        mic_track: ActiveMicTrack,
        updates: &mut Vec<SessionUpdate>,
    ) {
        let Some(mic_rec) = self.mic_recorder.as_mut() else {
            return;
        };

        if let Some(err) = mic_rec.take_failure() {
            Self::finalize_mic_record_from_probe(
                manifest,
                part_index,
                &mic_track,
                mic_rec.elapsed_ms(),
            );
            updates.push(SessionUpdate::Error(format!(
                "Mic recording stopped: {}",
                err.message
            )));
            return;
        }

        match mic_rec.stop() {
            Ok(info) => {
                if let Some(part) = manifest.parts.iter_mut().find(|p| p.index == part_index) {
                    if let Some(mic) = &mut part.mic {
                        mic.codec = info.codec;
                        mic.sample_rate = info.sample_rate;
                        mic.channels = info.channels;
                        mic.duration_ms = info.duration_ms;
                        mic.complete = true;
                    }
                }
            }
            Err(err) => {
                log::warn!(
                    "session {}: mic recorder.stop failed ({:?})",
                    manifest.id.0,
                    err.kind
                );
                Self::finalize_mic_record_from_probe(
                    manifest,
                    part_index,
                    &mic_track,
                    mic_rec.elapsed_ms(),
                );
                updates.push(SessionUpdate::Error(format!(
                    "Mic recording stopped: {}",
                    err.message
                )));
            }
        }
    }

    fn finalize_mic_record_from_probe(
        manifest: &mut SessionManifest,
        part_index: u32,
        mic_track: &ActiveMicTrack,
        recorder_elapsed_ms: u64,
    ) {
        let probed = probe_audio_file(&mic_track.path);
        let duration_ms = probed.map_or_else(
            || recorder_elapsed_ms.max(mic_track.last_elapsed_ms),
            |p| p.duration_ms,
        );
        if let Some(part) = manifest.parts.iter_mut().find(|p| p.index == part_index) {
            if let Some(mic) = &mut part.mic {
                mic.duration_ms = duration_ms;
                if let Some(p) = probed {
                    if mic.sample_rate == 0 {
                        mic.sample_rate = p.sample_rate;
                    }
                    if mic.channels == 0 {
                        mic.channels = p.channels;
                    }
                }
                mic.complete = true;
            }
        }
    }

    fn stop_recording(&mut self, updates: &mut Vec<SessionUpdate>) {
        if self.recording.is_none() {
            return;
        }

        // R1-14: if the system recorder already died asynchronously, finalize once with its single Error.
        if let Some(err) = self.recorder.take_failure() {
            self.finalize_recording_after_failure(err, updates);
            return;
        }

        // Flush any open/translating sentences at current recording timeline before stopping (C-6, R1-4).
        self.flush_pending_tap(updates);
        self.tap.clear_engine_map();

        let Some(mut rec) = self.recording.take() else {
            return;
        };

        let stop_res = self.recorder.stop();
        let now = self.clock.now();

        match stop_res {
            Ok(info) => {
                if let Some(part) = rec
                    .manifest
                    .parts
                    .iter_mut()
                    .find(|p| p.index == rec.part_index)
                {
                    part.codec = Some(info.codec);
                    part.sample_rate = info.sample_rate;
                    part.channels = info.channels;
                    part.duration_ms = info.duration_ms;
                    part.complete = true;
                }
            }
            Err(err) => {
                log::warn!(
                    "session {}: recorder.stop failed ({:?})",
                    rec.manifest.id.0,
                    err.kind
                );
                let fallback_dur =
                    probe_audio_file(&rec.part_path).map_or(rec.last_elapsed_ms, |p| p.duration_ms);
                if let Some(part) = rec
                    .manifest
                    .parts
                    .iter_mut()
                    .find(|p| p.index == rec.part_index)
                {
                    part.duration_ms = fallback_dur;
                    part.complete = true;
                }
                updates.push(SessionUpdate::Error(format!("Recording stop error: {err}")));
            }
        }

        // MS-5: also stop the microphone recorder and update its track metadata.
        if let Some(mic_track) = rec.mic.take() {
            self.stop_active_mic_track(&mut rec.manifest, rec.part_index, mic_track, updates);
        }

        rec.manifest.updated_at = now;
        if let Err(err) = self.store.save_manifest(&rec.manifest) {
            log::warn!(
                "session {}: failed to save manifest on stop: {err}",
                rec.manifest.id.0
            );
            updates.push(SessionUpdate::Error(format!(
                "Could not save session: {err}"
            )));
        }

        self.regenerate_transcript_txt(&rec.manifest, updates);
        self.active_session = Some(rec.manifest.id);

        let _ = self.refresh_summaries();
        updates.push(SessionUpdate::Recording(RecordingStatus::Idle));
        updates.push(SessionUpdate::List(self.summaries.clone()));
    }

    fn finalize_recording_after_failure(
        &mut self,
        err: AudioError,
        updates: &mut Vec<SessionUpdate>,
    ) {
        if self.recording.is_none() {
            updates.push(SessionUpdate::Error(format!("Recording error: {err}")));
            return;
        }

        self.flush_pending_tap(updates);
        self.tap.clear_engine_map();

        let Some(mut rec) = self.recording.take() else {
            updates.push(SessionUpdate::Error(format!("Recording error: {err}")));
            return;
        };

        let probed = probe_audio_file(&rec.part_path);
        let duration_ms = probed.map_or_else(
            || self.recorder.elapsed_ms().max(rec.last_elapsed_ms),
            |p| p.duration_ms,
        );

        if let Some(part) = rec
            .manifest
            .parts
            .iter_mut()
            .find(|p| p.index == rec.part_index)
        {
            part.duration_ms = duration_ms;
            if let Some(p) = probed {
                if part.sample_rate == 0 {
                    part.sample_rate = p.sample_rate;
                }
                if part.channels == 0 {
                    part.channels = p.channels;
                }
            }
            part.complete = true;
        }

        // MS-5: when system recorder dies, also stop microphone recorder if running.
        if let Some(mic_track) = rec.mic.take() {
            self.stop_active_mic_track(&mut rec.manifest, rec.part_index, mic_track, updates);
        }

        rec.manifest.updated_at = self.clock.now();
        if let Err(save_err) = self.store.save_manifest(&rec.manifest) {
            log::warn!(
                "session {}: failed to save manifest after failure: {save_err}",
                rec.manifest.id.0
            );
        }

        self.regenerate_transcript_txt(&rec.manifest, updates);
        self.active_session = Some(rec.manifest.id);
        let _ = self.refresh_summaries();

        updates.push(SessionUpdate::Recording(RecordingStatus::Idle));
        updates.push(SessionUpdate::List(self.summaries.clone()));
        updates.push(SessionUpdate::Error(format!("Recording error: {err}")));
    }

    /// Rewrites `transcript.txt` whenever `transcript.jsonl` has at least one line (R1-6).
    fn regenerate_transcript_txt(
        &self,
        manifest: &SessionManifest,
        updates: &mut Vec<SessionUpdate>,
    ) {
        match self.store.load_transcript(&manifest.id) {
            Ok(loaded) => {
                if loaded.lines.is_empty() {
                    return;
                }
                if let Err(err) = self.store.write_transcript_txt(manifest, &loaded.lines) {
                    log::warn!(
                        "session {}: failed to write transcript.txt: {err}",
                        manifest.id.0
                    );
                    updates.push(SessionUpdate::Error(format!(
                        "Could not write transcript file: {err}"
                    )));
                }
            }
            Err(err) => {
                log::warn!(
                    "session {}: failed to reload transcript for txt export: {err}",
                    manifest.id.0
                );
            }
        }
    }

    fn timeline_target(&self) -> Option<(SessionId, AudioPos)> {
        if let Some(rec) = &self.recording {
            return Some((
                rec.manifest.id.clone(),
                AudioPos {
                    part: rec.part_index,
                    offset_ms: self.recorder.elapsed_ms(),
                },
            ));
        }
        if let Some(player) = &self.player_state {
            if player.live_transcribing {
                return Some((
                    player.manifest.id.clone(),
                    AudioPos {
                        part: player.current_part_number(),
                        offset_ms: self.player.position_ms(),
                    },
                ));
            }
        }
        None
    }

    fn flush_pending_tap(&mut self, updates: &mut Vec<SessionUpdate>) {
        if self.tap.pending.is_empty() {
            return;
        }
        let Some((session_id, timeline_pos)) = self.timeline_target() else {
            self.tap.pending.clear();
            return;
        };

        let pending: Vec<(u64, LogEntry)> =
            std::mem::take(&mut self.tap.pending).into_iter().collect();
        for (line_no, entry) in pending {
            let start_pos = self
                .tap
                .seen_starts
                .get(&line_no)
                .copied()
                .unwrap_or(AudioPos {
                    part: timeline_pos.part,
                    offset_ms: timeline_pos
                        .offset_ms
                        .saturating_sub(self.cfg.caption_latency_ms),
                });
            let translation = if entry.state == EntryState::Failed {
                None
            } else {
                entry.translation.filter(|s| !s.is_empty())
            };
            let line = TranscriptLine {
                sentence: line_no,
                pos: start_pos,
                end_ms: Some(timeline_pos.offset_ms),
                at: entry.at,
                source: entry.source,
                translation,
                speaker: entry.speaker,
                lang: entry.lang,
            };
            self.commit_transcript_line(&session_id, line, updates);
        }
    }

    fn commit_transcript_line(
        &mut self,
        session_id: &SessionId,
        line: TranscriptLine,
        updates: &mut Vec<SessionUpdate>,
    ) {
        if let Err(err) = self.store.append_transcript_line(session_id, &line) {
            log::warn!(
                "session {}: failed to append transcript line: {err}",
                session_id.0
            );
            updates.push(SessionUpdate::Error(format!(
                "Could not save transcript: {err}"
            )));
        }
        let mut player_update = None;
        if let Some(player) = &mut self.player_state {
            if &player.manifest.id == session_id {
                upsert_transcript_line(&mut player.transcript, line.clone());
                player.transcript_dirty = true;
                player.current_line = player.compute_current_line(player.position_ms);
                if player.current_line != player.last_emitted_line {
                    player.last_emitted_line = player.current_line;
                    player_update = Some(player.status());
                }
            }
        }
        updates.push(SessionUpdate::TranscriptUpsert(line));
        if let Some(status) = player_update {
            updates.push(SessionUpdate::Player(status));
        }
    }

    /// Loads a part into `self.player`, using `load_tracks` when a microphone track exists and
    /// falling back to `load(sys_path)` with a once-per-open Notice if the mic track cannot open (MS-8).
    fn load_part_in_player(
        &mut self,
        session_id: &SessionId,
        part: &PartRecord,
        sys_path: &Path,
        mic_fallback_notified: &mut bool,
        updates: &mut Vec<SessionUpdate>,
    ) -> Result<MediaInfo, AudioError> {
        let Some(mic) = &part.mic else {
            return self.player.load(sys_path);
        };

        let mic_path_opt = self
            .store
            .checked_mic_path(session_id, mic)
            .filter(|p| p.is_file());

        if let Some(mic_path) = mic_path_opt {
            let tracks = [
                TrackSpec {
                    path: sys_path.to_path_buf(),
                    offset_ms: 0,
                },
                TrackSpec {
                    path: mic_path,
                    offset_ms: mic.offset_ms,
                },
            ];
            match self.player.load_tracks(&tracks) {
                Ok(info) => return Ok(info),
                Err(err) => {
                    log::warn!(
                        "session {}: load_tracks failed ({:?}); falling back to system track",
                        session_id.0,
                        err.kind
                    );
                }
            }
        }

        let info = self.player.load(sys_path)?;
        if !*mic_fallback_notified {
            *mic_fallback_notified = true;
            updates.push(SessionUpdate::Notice(
                "Could not open mic track; playing system audio only.".to_string(),
            ));
        }
        Ok(info)
    }

    fn close_previous_for_failed_open(&mut self, updates: &mut Vec<SessionUpdate>) {
        if self.player_state.is_some() {
            self.close_player_internal(updates, false);
            self.sync_gate();
            updates.push(SessionUpdate::Transcript(Vec::new()));
            updates.push(SessionUpdate::Player(PlayerStatus::Closed));
        }
    }

    fn open_manifest_in_player(
        &mut self,
        manifest: SessionManifest,
        list_needs_emit: bool,
        updates: &mut Vec<SessionUpdate>,
    ) {
        let Some(part_paths) = self.validate_manifest_part_paths(&manifest, updates) else {
            return;
        };

        let closed_previous = if self.player_state.is_some() {
            self.close_player_internal(updates, false);
            true
        } else {
            false
        };

        let mut mic_fallback_notified = false;
        let media_info = match self.load_part_in_player(
            &manifest.id,
            &manifest.parts[0],
            &part_paths[0],
            &mut mic_fallback_notified,
            updates,
        ) {
            Ok(info) => info,
            Err(err) => {
                log::warn!(
                    "session {}: player.load failed ({:?})",
                    manifest.id.0,
                    err.kind
                );
                if closed_previous {
                    // R1-5: notify UI that previous session was closed and recompute gate.
                    self.sync_gate();
                    updates.push(SessionUpdate::Transcript(Vec::new()));
                    updates.push(SessionUpdate::Player(PlayerStatus::Closed));
                }
                updates.push(SessionUpdate::Error(format!("Could not open audio: {err}")));
                return;
            }
        };

        let loaded = self.load_transcript_for_player(&manifest.id, updates);
        let observed_part_durations: Vec<u64> =
            manifest.parts.iter().map(|p| p.duration_ms).collect();
        let had_transcript_on_open = !loaded.lines.is_empty();
        let live_transcribing = !had_transcript_on_open && self.mode.captions();
        let now = self.clock.now();

        let mut state = OpenPlayer {
            manifest,
            part_paths,
            observed_part_durations,
            current_part_idx: 0,
            current_part_max_pos_ms: 0,
            total_duration_ms: None,
            position_ms: 0,
            playing: false,
            finished: false,
            transcript: loaded.lines.clone(),
            had_transcript_on_open,
            live_transcribing,
            transcript_dirty: false,
            mic_fallback_notified,
            current_line: None,
            last_emitted_sec: 0,
            last_emitted_playing: false,
            last_emitted_finished: false,
            last_emitted_line: None,
            last_emit_at: now,
        };
        let manifest_updated =
            state.apply_loaded_media_info(&self.store, self.clock.as_ref(), 0, media_info);
        state.recompute_total_duration();
        state.current_line = state.compute_current_line(0);
        state.last_emitted_line = state.current_line;

        let sid = state.manifest.id.clone();
        let status = state.status();
        self.player_state = Some(state);
        if live_transcribing {
            self.tap.begin_timeline(&self.store, &sid);
        } else {
            self.tap.clear_engine_map();
        }
        self.sync_gate();

        if list_needs_emit || manifest_updated {
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
        }
        updates.push(SessionUpdate::Transcript(loaded.lines));
        updates.push(SessionUpdate::Player(status));
    }

    fn validate_manifest_part_paths(
        &mut self,
        manifest: &SessionManifest,
        updates: &mut Vec<SessionUpdate>,
    ) -> Option<Vec<PathBuf>> {
        if manifest.parts.is_empty() {
            self.close_previous_for_failed_open(updates);
            updates.push(SessionUpdate::Error(
                "This session has no audio parts to play.".to_string(),
            ));
            return None;
        }

        let mut part_paths = Vec::with_capacity(manifest.parts.len());
        for part in &manifest.parts {
            match self.store.checked_part_path(&manifest.id, part) {
                Some(path) if path.is_file() => part_paths.push(path),
                _ => {
                    self.close_previous_for_failed_open(updates);
                    updates.push(SessionUpdate::Error(
                        "Original audio file not found.".to_string(),
                    ));
                    return None;
                }
            }
        }
        Some(part_paths)
    }

    fn load_transcript_for_player(
        &mut self,
        session_id: &SessionId,
        updates: &mut Vec<SessionUpdate>,
    ) -> crate::storage::TranscriptLoadResult {
        let loaded = match self.store.load_transcript(session_id) {
            Ok(res) => res,
            Err(err) => {
                log::warn!("session {}: failed to load transcript: {err}", session_id.0);
                self.maybe_push_corrupt_notice(
                    Some(
                        "Could not read transcript file; opening with an empty transcript."
                            .to_string(),
                    ),
                    updates,
                );
                crate::storage::TranscriptLoadResult::default()
            }
        };
        if loaded.skipped_lines > 0 {
            self.maybe_push_corrupt_notice(
                Some(format!(
                    "Skipped {} corrupted transcript lines.",
                    loaded.skipped_lines
                )),
                updates,
            );
        }
        loaded
    }

    fn close_player_internal(&mut self, updates: &mut Vec<SessionUpdate>, emit_closed: bool) {
        if self.player_state.is_none() {
            return;
        }
        // R1-4: flush pending sentences BEFORE player timeline disappears.
        self.flush_pending_tap(updates);
        self.tap.clear_engine_map();

        let Some(state) = self.player_state.take() else {
            return;
        };

        // R1-6: always regenerate transcript.txt on close whenever jsonl has lines.
        self.regenerate_transcript_txt(&state.manifest, updates);

        self.player.unload();
        self.sync_gate();

        if state.transcript_dirty {
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
        }
        if emit_closed {
            updates.push(SessionUpdate::Player(PlayerStatus::Closed));
        }
    }

    fn sync_player_after_seek_error(&mut self, updates: &mut Vec<SessionUpdate>, err_msg: String) {
        if let Some(state) = &mut self.player_state {
            let local_pos = self.player.position_ms();
            state.current_part_max_pos_ms = state.current_part_max_pos_ms.max(local_pos);
            let actual_pos = state
                .part_base_ms(state.current_part_idx)
                .saturating_add(local_pos);
            state.position_ms = actual_pos;
            state.playing = self.player.is_playing();
            state.finished =
                self.player.is_finished() && state.current_part_idx + 1 >= state.part_paths.len();
            state.current_line = state.compute_current_line(actual_pos);
            state.last_emitted_sec = actual_pos / 1_000;
            state.last_emitted_playing = state.playing;
            state.last_emitted_finished = state.finished;
            state.last_emitted_line = state.current_line;
            state.last_emit_at = self.clock.now();
            // R1-14: re-emit Player status even when seek fails.
            updates.push(SessionUpdate::Player(state.status()));
        }
        updates.push(SessionUpdate::Error(err_msg));
    }

    fn switch_player_to_part(
        &mut self,
        target_part_idx: usize,
        updates: &mut Vec<SessionUpdate>,
    ) -> Result<bool, AudioError> {
        let (sid, part, path, mut fallback_notified) = {
            let Some(state) = &self.player_state else {
                return Err(AudioError::new(AudioErrorKind::NotLoaded, "player closed"));
            };
            let Some(part) = state.manifest.parts.get(target_part_idx).cloned() else {
                return Err(AudioError::new(AudioErrorKind::NotLoaded, "invalid part"));
            };
            let Some(path) = state.part_paths.get(target_part_idx).cloned() else {
                return Err(AudioError::new(AudioErrorKind::NotLoaded, "invalid path"));
            };
            (
                state.manifest.id.clone(),
                part,
                path,
                state.mic_fallback_notified,
            )
        };

        let info = self.load_part_in_player(&sid, &part, &path, &mut fallback_notified, updates)?;

        let mut manifest_updated = false;
        if let Some(state) = &mut self.player_state {
            state.mic_fallback_notified = fallback_notified;
            state.current_part_idx = target_part_idx;
            state.current_part_max_pos_ms = 0;
            manifest_updated = state.apply_loaded_media_info(
                &self.store,
                self.clock.as_ref(),
                target_part_idx,
                info,
            );
        }
        Ok(manifest_updated)
    }

    fn seek_to_cumulative(&mut self, target_ms: u64, updates: &mut Vec<SessionUpdate>) {
        let (target_part_idx, local_offset, need_switch, was_playing) = {
            let Some(state) = &self.player_state else {
                return;
            };
            let clamped = match state.total_duration_ms {
                Some(total) => target_ms.min(total),
                None => target_ms,
            };
            let eff = state.effective_part_durations();
            let (idx, off) = resolve_part_and_offset(&eff, clamped);
            (idx, off, idx != state.current_part_idx, state.playing)
        };

        let mut manifest_updated = false;
        if need_switch {
            match self.switch_player_to_part(target_part_idx, updates) {
                Ok(updated) => manifest_updated = updated,
                Err(err) => {
                    self.sync_player_after_seek_error(
                        updates,
                        format!("Could not switch part: {err}"),
                    );
                    return;
                }
            }
        }

        if let Err(err) = self.player.seek_to(local_offset) {
            self.sync_player_after_seek_error(updates, format!("Could not seek: {err}"));
            return;
        }

        if was_playing && !self.player.is_finished() {
            self.player.play();
        }

        let Some(state) = &mut self.player_state else {
            return;
        };
        let local_pos = self.player.position_ms();
        state.current_part_max_pos_ms = state.current_part_max_pos_ms.max(local_pos);
        let actual_pos = state
            .part_base_ms(state.current_part_idx)
            .saturating_add(local_pos);
        state.position_ms = actual_pos;
        state.playing = self.player.is_playing();
        state.finished =
            self.player.is_finished() && state.current_part_idx + 1 >= state.part_paths.len();
        state.current_line = state.compute_current_line(actual_pos);
        state.last_emitted_sec = actual_pos / 1_000;
        state.last_emitted_playing = state.playing;
        state.last_emitted_finished = state.finished;
        state.last_emitted_line = state.current_line;
        state.last_emit_at = self.clock.now();
        let status = state.status();

        if manifest_updated {
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
        }
        updates.push(SessionUpdate::Player(status));
    }

    fn seek_to_line_index(&mut self, line_idx: usize, updates: &mut Vec<SessionUpdate>) {
        let (target_part_idx, offset_ms, need_switch, was_playing) = {
            let Some(state) = &self.player_state else {
                return;
            };
            let Some(line) = state.transcript.get(line_idx) else {
                return;
            };
            let idx = state
                .manifest
                .parts
                .iter()
                .position(|p| p.index == line.pos.part)
                .unwrap_or(0);
            (
                idx,
                line.pos.offset_ms,
                idx != state.current_part_idx,
                state.playing,
            )
        };

        let mut manifest_updated = false;
        if need_switch {
            match self.switch_player_to_part(target_part_idx, updates) {
                Ok(updated) => manifest_updated = updated,
                Err(err) => {
                    self.sync_player_after_seek_error(
                        updates,
                        format!("Could not switch part: {err}"),
                    );
                    return;
                }
            }
        }

        if let Err(err) = self.player.seek_to(offset_ms) {
            self.sync_player_after_seek_error(updates, format!("Could not jump to line: {err}"));
            return;
        }

        if was_playing && !self.player.is_finished() {
            self.player.play();
        }

        let Some(state) = &mut self.player_state else {
            return;
        };
        let local_pos = self.player.position_ms();
        state.current_part_max_pos_ms = state.current_part_max_pos_ms.max(local_pos);
        let actual_pos = state
            .part_base_ms(state.current_part_idx)
            .saturating_add(local_pos);
        state.position_ms = actual_pos;
        state.playing = self.player.is_playing();
        state.finished =
            self.player.is_finished() && state.current_part_idx + 1 >= state.part_paths.len();
        state.current_line = state.compute_current_line(actual_pos);
        state.last_emitted_sec = actual_pos / 1_000;
        state.last_emitted_playing = state.playing;
        state.last_emitted_finished = state.finished;
        state.last_emitted_line = state.current_line;
        state.last_emit_at = self.clock.now();
        let status = state.status();

        if manifest_updated {
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
        }
        updates.push(SessionUpdate::Player(status));
    }

    fn persist_last_open_dir(&self, file_path: &Path) {
        let Some(data_dir) = &self.cfg.data_dir else {
            return;
        };
        let Some(parent) = file_path.parent() else {
            return;
        };
        let parent_str = parent.to_string_lossy().into_owned();
        if let Err(err) = update_tui_config_key(
            data_dir,
            "last_open_dir",
            serde_json::Value::String(parent_str),
        ) {
            log::warn!("failed to persist last_open_dir in tui.json: {err}");
        }
    }
}

impl SessionBackend for SessionController {
    fn handle(&mut self, cmd: SessionCommand) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        match cmd {
            SessionCommand::SetMode(mode) => return self.set_mode(mode),
            SessionCommand::CycleMode => return self.set_mode(self.mode.next()),
            SessionCommand::SetMic(mic) => return self.set_mic(mic),
            SessionCommand::CycleMic => return self.set_mic(self.mic_mode.next()),
            SessionCommand::SetCaptionLocale(locale) => return self.set_caption_locale(locale),
            SessionCommand::SetTarget(lang) => return self.set_target_language(lang),
            SessionCommand::ToggleRecording => {
                if self.recording.is_some() {
                    self.stop_recording(&mut updates);
                } else if self.player_state.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "Cannot record during playback".to_string(),
                    ));
                } else {
                    let target = self.active_session.clone();
                    self.start_recording_into(target, &mut updates);
                }
            }
            SessionCommand::NewSession => {
                if self.recording.is_some() {
                    self.stop_recording(&mut updates);
                    self.active_session = None;
                    let prev_len = updates.len();
                    if self.start_recording_into(None, &mut updates) {
                        let mut filtered = Vec::with_capacity(updates.len());
                        for (idx, u) in updates.into_iter().enumerate() {
                            if idx < prev_len
                                && matches!(
                                    u,
                                    SessionUpdate::Recording(RecordingStatus::Idle)
                                        | SessionUpdate::List(_)
                                )
                            {
                                continue;
                            }
                            filtered.push(u);
                        }
                        updates = filtered;
                    }
                } else {
                    self.active_session = None;
                    updates.push(SessionUpdate::Notice(
                        "Next recording will start a new session.".to_string(),
                    ));
                }
            }
            SessionCommand::ContinueSession(id) => {
                if self.player_state.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "Cannot record during playback".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(m) if m.is_external() => {
                        updates.push(SessionUpdate::Notice(
                            "Cannot continue recording in an external file session.".to_string(),
                        ));
                        self.poll_mic_captions_state(false, &mut updates);
                        return updates;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!("Session not found: {err}")));
                        self.poll_mic_captions_state(false, &mut updates);
                        return updates;
                    }
                }
                if self.recording.is_some() {
                    self.stop_recording(&mut updates);
                }
                self.start_recording_into(Some(id), &mut updates);
            }
            SessionCommand::RefreshList => {
                let notice = self.refresh_summaries();
                updates.push(SessionUpdate::List(self.summaries.clone()));
                self.maybe_push_corrupt_notice(notice, &mut updates);
            }
            SessionCommand::Rename { id, name } => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    updates.push(SessionUpdate::Notice(
                        "Session name cannot be empty.".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(mut manifest) => {
                        manifest.name = trimmed.to_string();
                        manifest.updated_at = self.clock.now();
                        if let Err(err) = self.store.save_manifest(&manifest) {
                            updates.push(SessionUpdate::Error(format!(
                                "Could not rename session: {err}"
                            )));
                            self.poll_mic_captions_state(false, &mut updates);
                            return updates;
                        }
                        if let Some(rec) = &mut self.recording {
                            if rec.manifest.id == id {
                                rec.manifest.name = trimmed.to_string();
                                let mic_level = if rec.mic.is_some() {
                                    self.mic_recorder.as_ref().map(|r| r.level())
                                } else {
                                    None
                                };
                                updates.push(SessionUpdate::Recording(rec.status(
                                    self.recorder.elapsed_ms(),
                                    self.recorder.level(),
                                    mic_level,
                                )));
                            }
                        }
                        if let Some(p) = &mut self.player_state {
                            if p.manifest.id == id {
                                p.manifest.name = trimmed.to_string();
                                updates.push(SessionUpdate::Player(p.status()));
                            }
                        }
                        let _ = self.refresh_summaries();
                        updates.push(SessionUpdate::List(self.summaries.clone()));
                    }
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!(
                            "Could not rename session: {err}"
                        )));
                    }
                }
            }
            SessionCommand::Trash(id) => {
                let is_recording_target =
                    self.recording.as_ref().is_some_and(|r| r.manifest.id == id);
                let is_open_in_player = self
                    .player_state
                    .as_ref()
                    .is_some_and(|p| p.manifest.id == id);
                if is_recording_target || is_open_in_player {
                    updates.push(SessionUpdate::Notice(
                        "Cannot move a session to trash while recording or playing.".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                match self.store.trash_session(&id, self.clock.now()) {
                    Ok(_) => {
                        if self.active_session.as_ref() == Some(&id) {
                            self.active_session = None;
                        }
                        let _ = self.refresh_summaries();
                        updates.push(SessionUpdate::List(self.summaries.clone()));
                    }
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!(
                            "Could not move session to trash: {err}"
                        )));
                    }
                }
            }
            SessionCommand::OpenSession(id) => {
                if self.recording.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "Cannot play while recording".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(manifest) => self.open_manifest_in_player(manifest, false, &mut updates),
                    Err(err) => {
                        self.close_previous_for_failed_open(&mut updates);
                        updates.push(SessionUpdate::Error(format!(
                            "Could not open session: {err}"
                        )));
                    }
                }
            }
            SessionCommand::OpenFile(path) => {
                if self.recording.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "Cannot play while recording".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                let normalized = normalize_external_path(&path);
                if !normalized.is_file() {
                    self.close_previous_for_failed_open(&mut updates);
                    updates.push(SessionUpdate::Error(
                        "Original audio file not found.".to_string(),
                    ));
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                }
                match self
                    .store
                    .find_or_create_external_session(&normalized, self.clock.now())
                {
                    Ok((manifest, created)) => {
                        self.persist_last_open_dir(&normalized);
                        self.open_manifest_in_player(manifest, created, &mut updates);
                    }
                    Err(err) => {
                        self.close_previous_for_failed_open(&mut updates);
                        updates.push(SessionUpdate::Error(format!(
                            "Could not open external file: {err}"
                        )));
                    }
                }
            }
            SessionCommand::ClosePlayer => {
                self.close_player_internal(&mut updates, true);
            }
            SessionCommand::PlayPause => {
                let Some((was_finished, need_reload_first)) = self
                    .player_state
                    .as_ref()
                    .map(|s| (s.finished, s.current_part_idx != 0))
                else {
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                };

                let mut manifest_updated = false;
                if was_finished {
                    if need_reload_first {
                        match self.switch_player_to_part(0, &mut updates) {
                            Ok(updated) => manifest_updated = updated,
                            Err(err) => {
                                updates.push(SessionUpdate::Error(format!(
                                    "Could not start playback: {err}"
                                )));
                                self.poll_mic_captions_state(false, &mut updates);
                                return updates;
                            }
                        }
                    }
                    let _ = self.player.seek_to(0);
                    self.player.play();
                    if let Some(state) = &mut self.player_state {
                        state.position_ms = 0;
                        state.finished = false;
                        state.playing = self.player.is_playing();
                    }
                } else if self.player.is_playing() {
                    self.player.pause();
                    if let Some(state) = &mut self.player_state {
                        state.playing = self.player.is_playing();
                    }
                } else {
                    self.player.play();
                    if let Some(state) = &mut self.player_state {
                        state.playing = self.player.is_playing();
                    }
                }

                if let Some(state) = &mut self.player_state {
                    state.current_line = state.compute_current_line(state.position_ms);
                    state.last_emitted_playing = state.playing;
                    state.last_emitted_finished = state.finished;
                    state.last_emitted_line = state.current_line;
                    state.last_emit_at = self.clock.now();
                    let status = state.status();
                    if manifest_updated {
                        let _ = self.refresh_summaries();
                        updates.push(SessionUpdate::List(self.summaries.clone()));
                    }
                    updates.push(SessionUpdate::Player(status));
                }
            }
            SessionCommand::SeekBy(delta_ms) => {
                let Some(current) = self.player_state.as_ref().map(|p| p.position_ms) else {
                    self.poll_mic_captions_state(false, &mut updates);
                    return updates;
                };
                let target = if delta_ms >= 0 {
                    current.saturating_add(delta_ms.unsigned_abs())
                } else {
                    current.saturating_sub(delta_ms.unsigned_abs())
                };
                self.seek_to_cumulative(target, &mut updates);
            }
            SessionCommand::SeekTo(target_ms) => {
                self.seek_to_cumulative(target_ms, &mut updates);
            }
            SessionCommand::SeekToLine(idx) => {
                self.seek_to_line_index(idx, &mut updates);
            }
        }
        self.poll_mic_captions_state(false, &mut updates);
        updates
    }

    fn on_ui_update(&mut self, update: &UiUpdate) -> Vec<SessionUpdate> {
        let UiUpdate::EntryUpsert(entry) = update else {
            return Vec::new();
        };
        let Some((session_id, timeline_pos)) = self.timeline_target() else {
            return Vec::new();
        };

        // R1-1: map engine sentence ID to session-unique line number.
        let line_no = self.tap.line_no_for_engine_id(entry.id.0);
        let start_pos = *self
            .tap
            .seen_starts
            .entry(line_no)
            .or_insert_with(|| AudioPos {
                part: timeline_pos.part,
                offset_ms: timeline_pos
                    .offset_ms
                    .saturating_sub(self.cfg.caption_latency_ms),
            });

        let mut updates = Vec::new();
        match entry.state {
            EntryState::Open | EntryState::Translating => {
                self.tap.pending.insert(line_no, entry.clone());
            }
            EntryState::Done | EntryState::Failed => {
                self.tap.pending.remove(&line_no);
                let translation = if entry.state == EntryState::Failed {
                    None
                } else {
                    entry
                        .translation
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                };
                // MS-7: copy LogEntry.speaker and re-append even if only speaker changed.
                let line = TranscriptLine {
                    sentence: line_no,
                    pos: start_pos,
                    end_ms: Some(timeline_pos.offset_ms),
                    at: entry.at,
                    source: entry.source.clone(),
                    translation,
                    speaker: entry.speaker,
                    lang: entry.lang,
                };
                self.commit_transcript_line(&session_id, line, &mut updates);
            }
        }
        updates
    }

    fn tick(&mut self) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();

        if let Some(err) = self.recorder.take_failure() {
            self.finalize_recording_after_failure(err, &mut updates);
        }

        // MS-5: if only the microphone recorder died, finalize the mic track and keep system recording.
        if let Some(mic_err) = self.mic_recorder.as_mut().and_then(|r| r.take_failure()) {
            let mic_elapsed = self.mic_recorder.as_ref().map_or(0, |r| r.elapsed_ms());
            if let Some(rec) = &mut self.recording {
                if let Some(mic_track) = rec.mic.take() {
                    Self::finalize_mic_record_from_probe(
                        &mut rec.manifest,
                        rec.part_index,
                        &mic_track,
                        mic_elapsed,
                    );
                    rec.manifest.updated_at = self.clock.now();
                    let _ = self.store.save_manifest(&rec.manifest);
                    let elapsed_ms = self.recorder.elapsed_ms();
                    let level = self.recorder.level();
                    updates.push(SessionUpdate::Recording(
                        rec.status(elapsed_ms, level, None),
                    ));
                }
            }
            updates.push(SessionUpdate::Error(format!(
                "Mic recording stopped: {}",
                mic_err.message
            )));
        }

        if let Some(err) = self.player.take_failure() {
            if self.player_state.is_some() {
                self.close_player_internal(&mut updates, true);
            }
            updates.push(SessionUpdate::Error(format!("Playback error: {err}")));
        }

        let now = self.clock.now();

        if let Some(rec) = &mut self.recording {
            let elapsed_ms = self.recorder.elapsed_ms();
            let level = self.recorder.level();
            rec.last_elapsed_ms = elapsed_ms;

            let mic_level = if let Some(mic_track) = &mut rec.mic {
                if let Some(mic_rec) = &self.mic_recorder {
                    mic_track.last_elapsed_ms = mic_rec.elapsed_ms();
                    Some(mic_rec.level())
                } else {
                    None
                }
            } else {
                None
            };

            let sec = elapsed_ms / 1_000;
            let bucket = level_bucket(level);
            let mic_bucket_changed = match (&rec.mic, mic_level) {
                (Some(mt), Some(ml)) => level_bucket(ml) != mt.last_emitted_level_bucket,
                _ => false,
            };
            let changed = sec != rec.last_emitted_sec
                || bucket != rec.last_emitted_level_bucket
                || mic_bucket_changed;
            let elapsed_wall = now.as_millis().saturating_sub(rec.last_emit_at.as_millis());
            let throttled = elapsed_wall > 0 && elapsed_wall < TICK_MIN_INTERVAL_MS;

            if changed && !throttled {
                rec.last_emitted_sec = sec;
                rec.last_emitted_level_bucket = bucket;
                if let (Some(mt), Some(ml)) = (&mut rec.mic, mic_level) {
                    mt.last_emitted_level_bucket = level_bucket(ml);
                }
                rec.last_emit_at = now;
                updates.push(SessionUpdate::Recording(
                    rec.status(elapsed_ms, level, mic_level),
                ));
            }
        }

        let mut list_needs_refresh = false;
        let mut advance_to_next_part: Option<usize> = None;
        if let Some(state) = &mut self.player_state {
            let local_pos = self.player.position_ms();
            state.current_part_max_pos_ms = state.current_part_max_pos_ms.max(local_pos);

            if self.player.is_finished() && !state.finished {
                let idx = state.current_part_idx;
                let end_pos = local_pos.max(state.current_part_max_pos_ms);
                if let Some(slot) = state.observed_part_durations.get_mut(idx) {
                    *slot = (*slot).max(end_pos);
                }

                // R1-7: if this part's duration was still unknown (0), record its end position.
                if let Some(part) = state.manifest.parts.get_mut(idx) {
                    if part.duration_ms == 0 && end_pos > 0 {
                        part.duration_ms = end_pos;
                        state.manifest.updated_at = now;
                        let _ = self.store.save_manifest(&state.manifest);
                        state.recompute_total_duration();
                        list_needs_refresh = true;
                    }
                }

                if idx + 1 < state.part_paths.len() {
                    advance_to_next_part = Some(idx + 1);
                } else {
                    state.finished = true;
                    state.playing = false;
                    state.position_ms = state
                        .total_duration_ms
                        .unwrap_or_else(|| state.part_base_ms(idx).saturating_add(end_pos));
                }
            }
        }

        let mut force_emit = false;
        if let Some(next_idx) = advance_to_next_part {
            match self.switch_player_to_part(next_idx, &mut updates) {
                Ok(updated) => {
                    if updated {
                        list_needs_refresh = true;
                    }
                    self.player.play();
                    if let Some(state) = &mut self.player_state {
                        state.finished = false;
                    }
                    force_emit = true;
                }
                Err(err) => {
                    if let Some(state) = &mut self.player_state {
                        state.playing = false;
                        state.finished = true;
                    }
                    updates.push(SessionUpdate::Error(format!(
                        "Could not open next part: {err}"
                    )));
                    force_emit = true;
                }
            }
        }

        if let Some(state) = &mut self.player_state {
            if state.finished && !state.last_emitted_finished {
                force_emit = true;
            }
            if !state.finished {
                let cur_local = self.player.position_ms();
                state.current_part_max_pos_ms = state.current_part_max_pos_ms.max(cur_local);
                state.position_ms = state
                    .part_base_ms(state.current_part_idx)
                    .saturating_add(cur_local);
                state.playing = self.player.is_playing();
            }
            state.current_line = state.compute_current_line(state.position_ms);

            let sec = state.position_ms / 1_000;
            let state_changed = force_emit
                || state.playing != state.last_emitted_playing
                || state.finished != state.last_emitted_finished
                || state.current_line != state.last_emitted_line;
            let sec_changed = sec != state.last_emitted_sec;
            let elapsed_wall = now
                .as_millis()
                .saturating_sub(state.last_emit_at.as_millis());
            let throttled = elapsed_wall > 0 && elapsed_wall < TICK_MIN_INTERVAL_MS;

            if state_changed || (sec_changed && !throttled) {
                state.last_emitted_sec = sec;
                state.last_emitted_playing = state.playing;
                state.last_emitted_finished = state.finished;
                state.last_emitted_line = state.current_line;
                state.last_emit_at = now;
                updates.push(SessionUpdate::Player(state.status()));
            }
        }

        if list_needs_refresh {
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
        }

        // MS-10: emit Mic update (and Error once on Failed) when gate state changes.
        self.poll_mic_captions_state(false, &mut updates);

        updates
    }

    fn wants_tick(&self) -> bool {
        // R1-3, MS-10, S-L3: judge solely by last-reported controller state.
        self.recording.is_some()
            || self
                .player_state
                .as_ref()
                .is_some_and(|p| p.playing && !p.finished)
            || self.last_emitted_mic_state == MicCaptionsState::Pending
            || matches!(
                self.last_emitted_caption_locale,
                CaptionLocaleState::Applying { .. }
            )
    }

    fn snapshot(&self) -> Vec<SessionUpdate> {
        let mut updates = vec![
            SessionUpdate::Mode(self.mode),
            SessionUpdate::Mic {
                mode: self.mic_mode,
                captions: self.gate.mic_captions_state(),
            },
            SessionUpdate::Languages(LanguageStatus {
                caption: self.gate.caption_locale_state(),
                installed: self.cfg.installed_caption_locales.clone(),
                target: self.gate.target_language(),
            }),
            SessionUpdate::Recording(self.current_recording_status()),
            SessionUpdate::List(self.summaries.clone()),
            SessionUpdate::Player(self.current_player_status()),
        ];
        // R1-14: emit corrupt-file notice at most once per app run.
        self.maybe_push_corrupt_notice(self.startup_notice.clone(), &mut updates);
        updates
    }

    fn shutdown(&mut self) -> Vec<SessionUpdate> {
        let mut updates = Vec::new();
        if self.recording.is_some() {
            self.stop_recording(&mut updates);
        }
        if self.player_state.is_some() {
            self.close_player_internal(&mut updates, true);
        }
        updates
    }
}

/// Computes the index of the last transcript line whose cumulative start time is `<= position_ms` (C-8).
#[must_use]
pub fn current_line_index(
    manifest: &SessionManifest,
    lines: &[TranscriptLine],
    position_ms: u64,
) -> Option<usize> {
    let eff = effective_part_durations_from_lines(manifest, lines);
    current_line_index_with_durations(manifest, lines, &eff, position_ms)
}

fn current_line_index_with_durations(
    manifest: &SessionManifest,
    lines: &[TranscriptLine],
    effective_part_durations: &[u64],
    position_ms: u64,
) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let count_le = lines.partition_point(|line| {
        manifest.cumulative_ms_with_durations(line.pos, effective_part_durations) <= position_ms
    });
    count_le.checked_sub(1)
}

fn resolve_part_and_offset(effective_part_durations: &[u64], cumulative_ms: u64) -> (usize, u64) {
    if effective_part_durations.is_empty() {
        return (0, cumulative_ms);
    }
    let mut base = 0u64;
    for (idx, &dur) in effective_part_durations.iter().enumerate() {
        let end = base.saturating_add(dur);
        let is_last = idx + 1 >= effective_part_durations.len();
        if cumulative_ms < end || is_last {
            return (idx, cumulative_ms.saturating_sub(base));
        }
        base = end;
    }
    (0, cumulative_ms)
}

fn level_bucket(level: Level) -> (u8, u8) {
    let quantize = |v: f32| -> u8 {
        if !v.is_finite() || v <= 0.0 {
            0
        } else {
            ((v.clamp(0.0, 1.0) * 8.0).round() as u8).min(8)
        }
    };
    (quantize(level.peak), quantize(level.rms))
}

#[cfg(test)]
mod start_recording_pinning_tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::sync::Mutex;

    use rtt_session_core::PartInfo;
    use rtt_testkit::ManualClock;

    use crate::testing::{write_stub_audio_file, FakeEngineGate, FakePlayer, FakeRecorder};

    static CTRL_PIN_SEQ: AtomicU64 = AtomicU64::new(0);
    const BASE_TS_MS: i64 = 1_764_000_000_000;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = CTRL_PIN_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("rtt-ctrl-pin-{tag}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct PartialFileFailingRecorder;

    impl Recorder for PartialFileFailingRecorder {
        fn start(&mut self, out_path: &Path, _cfg: &RecorderConfig) -> Result<(), AudioError> {
            fs::write(out_path, b"partial-audio-bytes").expect("write partial file");
            Err(AudioError::new(
                AudioErrorKind::Backend,
                "failed after creating partial file",
            ))
        }

        fn is_recording(&self) -> bool {
            false
        }

        fn elapsed_ms(&self) -> u64 {
            0
        }

        fn level(&self) -> Level {
            Level::default()
        }

        fn stop(&mut self) -> Result<PartInfo, AudioError> {
            Err(AudioError::new(AudioErrorKind::Backend, "not recording"))
        }

        fn take_failure(&mut self) -> Option<AudioError> {
            None
        }
    }

    struct FlacUnsupportedWavFailingRecorder {
        seen_paths: Arc<Mutex<Vec<(PathBuf, AudioCodec)>>>,
        saw_wav_in_manifest: Arc<AtomicBool>,
    }

    impl Recorder for FlacUnsupportedWavFailingRecorder {
        fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
            self.seen_paths
                .lock()
                .unwrap()
                .push((out_path.to_path_buf(), cfg.codec));
            if cfg.codec == AudioCodec::Flac {
                return Err(AudioError::new(
                    AudioErrorKind::Unsupported,
                    "flac unsupported",
                ));
            }
            let manifest_path = out_path.parent().unwrap().join("session.json");
            let raw = fs::read_to_string(manifest_path).unwrap();
            let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let file_name = out_path.file_name().unwrap().to_str().unwrap();
            let part = &json["parts"].as_array().unwrap()[0];
            if part["file"].as_str() == Some(file_name)
                && part["codec"].as_str() == Some("wav")
                && part["mic"]["codec"].as_str() == Some("wav")
            {
                self.saw_wav_in_manifest.store(true, Ordering::SeqCst);
            }
            Err(AudioError::new(
                AudioErrorKind::NoDevice,
                "wav retry failed",
            ))
        }

        fn is_recording(&self) -> bool {
            false
        }

        fn elapsed_ms(&self) -> u64 {
            0
        }

        fn level(&self) -> Level {
            Level::default()
        }

        fn stop(&mut self) -> Result<PartInfo, AudioError> {
            Err(AudioError::new(AudioErrorKind::Backend, "not recording"))
        }

        fn take_failure(&mut self) -> Option<AudioError> {
            None
        }
    }

    struct CountingMicRecorder {
        starts: Arc<AtomicUsize>,
        seen_paths: Arc<Mutex<Vec<(PathBuf, AudioCodec)>>>,
        fail_msg: Option<&'static str>,
    }

    impl Recorder for CountingMicRecorder {
        fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            self.seen_paths
                .lock()
                .unwrap()
                .push((out_path.to_path_buf(), cfg.codec));
            if let Some(msg) = self.fail_msg {
                return Err(AudioError::new(AudioErrorKind::NoDevice, msg));
            }
            Ok(())
        }

        fn is_recording(&self) -> bool {
            false
        }

        fn elapsed_ms(&self) -> u64 {
            0
        }

        fn level(&self) -> Level {
            Level::default()
        }

        fn stop(&mut self) -> Result<PartInfo, AudioError> {
            Err(AudioError::new(AudioErrorKind::Backend, "not recording"))
        }

        fn take_failure(&mut self) -> Option<AudioError> {
            None
        }
    }

    #[test]
    fn start_recording_into_rejects_external_session_without_mutating_state() {
        let dir = TempDir::new("external-reject");
        let sessions_dir = dir.0.join("sessions");
        let ext_wav = dir.0.join("external.wav");
        write_stub_audio_file(&ext_wav, AudioCodec::Wav, 16_000, 1, 2_000).unwrap();

        let store = SessionStore::new(&sessions_dir, UtcOffset::UTC);
        let (ext_manifest, _) = store
            .find_or_create_external_session(&ext_wav, Timestamp::from_millis(BASE_TS_MS))
            .unwrap();

        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.utc_offset = UtcOffset::UTC;
        let mut ctrl = SessionController::new(
            cfg,
            Box::new(FakeRecorder::new()),
            Box::new(FakePlayer::new()),
            Arc::new(FakeEngineGate::new()),
            Arc::new(ManualClock::from_millis(BASE_TS_MS)),
        );

        let mut updates = Vec::new();
        let started = ctrl.start_recording_into(Some(ext_manifest.id.clone()), &mut updates);
        assert!(!started);
        assert!(ctrl.recording.is_none());
        assert!(ctrl.active_session.is_none());
        assert_eq!(
            updates,
            vec![SessionUpdate::Notice(
                "Cannot continue recording in an external file session.".to_string()
            )]
        );
    }

    #[test]
    fn start_recording_into_keeps_pending_part_when_partial_file_created_before_error() {
        let dir = TempDir::new("partial-file");
        let sessions_dir = dir.0.join("sessions");
        let mic_starts = Arc::new(AtomicUsize::new(0));

        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.utc_offset = UtcOffset::UTC;
        cfg.initial_mic = MicMode::Record;
        let mut ctrl = SessionController::new(
            cfg,
            Box::new(PartialFileFailingRecorder),
            Box::new(FakePlayer::new()),
            Arc::new(FakeEngineGate::new()),
            Arc::new(ManualClock::from_millis(BASE_TS_MS)),
        )
        .with_mic_recorder(Box::new(CountingMicRecorder {
            starts: Arc::clone(&mic_starts),
            seen_paths: Arc::new(Mutex::new(Vec::new())),
            fail_msg: None,
        }));

        let updates = ctrl.handle(SessionCommand::ToggleRecording);
        assert!(ctrl.recording.is_none());
        assert_eq!(mic_starts.load(Ordering::SeqCst), 0);

        let sid = ctrl.active_session().expect("session kept active").clone();
        let manifest = ctrl.store().load_manifest(&sid).unwrap();
        assert_eq!(
            manifest.parts.len(),
            1,
            "pending part must be preserved when partial audio file exists on disk"
        );
        assert!(!manifest.parts[0].complete);

        let list_idx = updates
            .iter()
            .position(|u| matches!(u, SessionUpdate::List(_)))
            .expect("List update emitted");
        let err_idx = updates
            .iter()
            .position(|u| matches!(u, SessionUpdate::Error(m) if m.starts_with("Could not start recording:")))
            .expect("Error update emitted");
        assert!(list_idx < err_idx);
    }

    #[test]
    fn start_recording_into_flac_fallback_to_wav_retry_failure_rolls_back_manifest_and_skips_mic() {
        let dir = TempDir::new("flac-wav-fail");
        let sessions_dir = dir.0.join("sessions");
        let seen_paths = Arc::new(Mutex::new(Vec::new()));
        let saw_wav_in_manifest = Arc::new(AtomicBool::new(false));
        let mic_starts = Arc::new(AtomicUsize::new(0));

        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.utc_offset = UtcOffset::UTC;
        cfg.initial_mic = MicMode::Record;
        let mut ctrl = SessionController::new(
            cfg,
            Box::new(FlacUnsupportedWavFailingRecorder {
                seen_paths: Arc::clone(&seen_paths),
                saw_wav_in_manifest: Arc::clone(&saw_wav_in_manifest),
            }),
            Box::new(FakePlayer::new()),
            Arc::new(FakeEngineGate::new()),
            Arc::new(ManualClock::from_millis(BASE_TS_MS)),
        )
        .with_mic_recorder(Box::new(CountingMicRecorder {
            starts: Arc::clone(&mic_starts),
            seen_paths: Arc::new(Mutex::new(Vec::new())),
            fail_msg: None,
        }));

        let updates = ctrl.handle(SessionCommand::ToggleRecording);
        assert!(ctrl.recording.is_none());
        assert_eq!(mic_starts.load(Ordering::SeqCst), 0);
        assert!(
            saw_wav_in_manifest.load(Ordering::SeqCst),
            "manifest must be persisted with wav metadata before wav retry"
        );
        let calls = seen_paths.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].1, AudioCodec::Flac);
        assert_eq!(calls[1].1, AudioCodec::Wav);

        let sid = ctrl.active_session().expect("session kept active").clone();
        let manifest = ctrl.store().load_manifest(&sid).unwrap();
        assert!(
            manifest.parts.is_empty(),
            "failed wav retry with no created files must pop pending part"
        );
        assert!(!updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::Recording(RecordingStatus::Active { .. }))));
        assert!(!updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::Notice(_))));
        assert!(updates.iter().any(|u| matches!(
            u,
            SessionUpdate::Error(m) if m.contains("wav retry failed")
        )));
    }

    #[test]
    fn start_recording_into_flac_fallback_with_mic_failure_emits_updates_in_exact_order() {
        let dir = TempDir::new("flac-mic-fail");
        let sessions_dir = dir.0.join("sessions");
        let rec = FakeRecorder::new();
        rec.set_unsupported_codec(AudioCodec::Flac);
        let mic_starts = Arc::new(AtomicUsize::new(0));
        let mic_seen = Arc::new(Mutex::new(Vec::new()));

        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.utc_offset = UtcOffset::UTC;
        cfg.initial_mic = MicMode::Record;
        let mut ctrl = SessionController::new(
            cfg,
            Box::new(rec),
            Box::new(FakePlayer::new()),
            Arc::new(FakeEngineGate::new()),
            Arc::new(ManualClock::from_millis(BASE_TS_MS)),
        )
        .with_mic_recorder(Box::new(CountingMicRecorder {
            starts: Arc::clone(&mic_starts),
            seen_paths: Arc::clone(&mic_seen),
            fail_msg: Some("mic missing"),
        }));

        let updates = ctrl.handle(SessionCommand::ToggleRecording);
        assert!(ctrl.recording.is_some());
        assert_eq!(mic_starts.load(Ordering::SeqCst), 1);
        let mic_calls = mic_seen.lock().unwrap();
        assert_eq!(mic_calls[0].1, AudioCodec::Wav);
        assert!(mic_calls[0]
            .0
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with(".mic.wav"));

        let sid = ctrl.active_session().unwrap().clone();
        let manifest = ctrl.store().load_manifest(&sid).unwrap();
        assert_eq!(manifest.parts.len(), 1);
        assert_eq!(manifest.parts[0].codec, Some(AudioCodec::Wav));
        assert!(manifest.parts[0].mic.is_none());

        let rec_idx = updates
            .iter()
            .position(|u| {
                matches!(
                    u,
                    SessionUpdate::Recording(RecordingStatus::Active {
                        mic_level: None,
                        ..
                    })
                )
            })
            .expect("Recording Active update");
        let list_idx = updates
            .iter()
            .position(|u| matches!(u, SessionUpdate::List(_)))
            .expect("List update");
        let notice_idx = updates
            .iter()
            .position(|u| {
                matches!(
                    u,
                    SessionUpdate::Notice(m)
                        if m == "FLAC encoding is not supported; recording in WAV format."
                )
            })
            .expect("FLAC fallback Notice");
        let err_idx = updates
            .iter()
            .position(|u| matches!(u, SessionUpdate::Error(m) if m == "Could not record mic: mic missing"))
            .expect("Mic start Error");
        assert!(rec_idx < list_idx && list_idx < notice_idx && notice_idx < err_idx);
    }

    #[test]
    fn start_recording_into_create_session_failure_emits_error_and_leaves_idle() {
        let dir = TempDir::new("create-fail");
        let blocking_file = dir.0.join("sessions-as-file");
        fs::write(&blocking_file, b"not a directory").unwrap();

        let mut cfg = SessionControllerConfig::new(&blocking_file);
        cfg.utc_offset = UtcOffset::UTC;
        let mut ctrl = SessionController::new(
            cfg,
            Box::new(FakeRecorder::new()),
            Box::new(FakePlayer::new()),
            Arc::new(FakeEngineGate::new()),
            Arc::new(ManualClock::from_millis(BASE_TS_MS)),
        );

        let updates = ctrl.handle(SessionCommand::ToggleRecording);
        assert!(ctrl.recording.is_none());
        assert!(ctrl.active_session.is_none());
        assert!(updates.iter().any(|u| matches!(
            u,
            SessionUpdate::Error(m) if m.starts_with("Could not create session:")
        )));
    }
}

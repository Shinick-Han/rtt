//! Single-threaded [`SessionController`] implementing [`SessionBackend`] (rules C-1 ~ C-10, R1).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rtt_core::{Clock, EntryState, LogEntry, Timestamp, UiUpdate};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, AudioPos, CaptureSource, EngineGate, Level, MediaInfo,
    PartOrigin, Player, PlayerStatus, Recorder, RecorderConfig, RecordingStatus, SessionBackend,
    SessionCommand, SessionId, SessionSummary, SessionUpdate, TranscriptLine, WorkMode,
};
use time::UtcOffset;

use crate::config::{update_tui_config_key, TuiConfig, DEFAULT_CAPTION_LATENCY_MS};
use crate::media_probe::probe_audio_file;
use crate::storage::{
    effective_part_durations_from_lines, normalize_external_path, part_filename,
    upsert_transcript_line, PartRecord, SessionManifest, SessionStore,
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
    /// Local UTC offset used to format `YYYYMMDD-HHMMSS` session directory names.
    pub utc_offset: UtcOffset,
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
            utc_offset: crate::local_utc_offset(),
        }
    }

    /// Builds a [`SessionControllerConfig`] from a loaded [`TuiConfig`].
    #[must_use]
    pub fn from_tui_config(
        tui: &TuiConfig,
        user_profile: Option<&std::path::Path>,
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
            utc_offset,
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
struct ActiveRecording {
    manifest: SessionManifest,
    part_index: u32,
    part_path: PathBuf,
    last_elapsed_ms: u64,
    last_emitted_sec: u64,
    last_emitted_level_bucket: (u8, u8),
    last_emit_at: Timestamp,
}

impl ActiveRecording {
    fn status(&self, elapsed_ms: u64, level: Level) -> RecordingStatus {
        RecordingStatus::Active {
            session: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            part: self.part_index,
            elapsed_ms,
            level,
            mic_level: None,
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
    player: Box<dyn Player>,
    gate: Arc<dyn EngineGate>,
    clock: Arc<dyn Clock>,
    mode: WorkMode,
    active_session: Option<SessionId>,
    recording: Option<ActiveRecording>,
    player_state: Option<OpenPlayer>,
    tap: TranscriptTap,
    summaries: Vec<SessionSummary>,
    startup_notice: Option<String>,
    corrupt_notice_emitted: AtomicBool,
    flac_fallback_notified: bool,
}

impl SessionController {
    /// Creates a new [`SessionController`], runs S-8/R1-6 startup recovery/scan, and syncs [`EngineGate`].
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

        let ctrl = Self {
            cfg,
            store,
            recorder,
            player,
            gate,
            clock,
            mode,
            active_session: None,
            recording: None,
            player_state: None,
            tap: TranscriptTap::default(),
            summaries: scan.summaries,
            startup_notice: scan.notice,
            corrupt_notice_emitted: AtomicBool::new(false),
            flac_fallback_notified: false,
        };
        ctrl.sync_gate();
        ctrl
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
        self.gate.set_captions(self.mode.captions() && !following);
        self.gate.set_translation(self.mode.translation());
    }

    fn current_recording_status(&self) -> RecordingStatus {
        match &self.recording {
            Some(rec) => rec.status(self.recorder.elapsed_ms(), self.recorder.level()),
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
        updates
    }

    fn start_recording_into(
        &mut self,
        target_session: Option<SessionId>,
        updates: &mut Vec<SessionUpdate>,
    ) -> bool {
        let now = self.clock.now();
        let mut manifest = match target_session {
            Some(id) => match self.store.load_manifest(&id) {
                Ok(m) if !m.is_external() => m,
                Ok(_) => {
                    updates.push(SessionUpdate::Notice(
                        "외부 파일 세션에는 이어서 녹음할 수 없습니다.".to_string(),
                    ));
                    return false;
                }
                Err(_) => match self.store.create_session(now, None) {
                    Ok(m) => m,
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!("세션 생성 실패: {err}")));
                        return false;
                    }
                },
            },
            None => match self.store.create_session(now, None) {
                Ok(m) => m,
                Err(err) => {
                    updates.push(SessionUpdate::Error(format!("세션 생성 실패: {err}")));
                    return false;
                }
            },
        };

        // R1-13: keep session active even if recording start fails so 0-part sessions are reused.
        self.active_session = Some(manifest.id.clone());

        let session_dir = match self.store.validated_session_dir(&manifest.id) {
            Ok(d) => d,
            Err(err) => {
                updates.push(SessionUpdate::Error(format!("세션 경로 오류: {err}")));
                return false;
            }
        };

        // R1-11: next part index = max(manifest max index, max part-NNN.* on disk) + 1.
        let mut part_index = match self.store.next_part_index_safe(&manifest) {
            Ok(idx) => idx,
            Err(err) => {
                updates.push(SessionUpdate::Error(format!("파트 번호 계산 실패: {err}")));
                return false;
            }
        };

        let channels = if self.cfg.record_channels == 2 { 2 } else { 1 };
        let mut codec = self.cfg.record_codec;
        let mut file_name = part_filename(part_index, codec);
        let mut part_path = session_dir.join(&file_name);
        while part_path.exists() {
            part_index = part_index.saturating_add(1);
            file_name = part_filename(part_index, codec);
            part_path = session_dir.join(&file_name);
        }

        // R1-11: persist complete: false in session.json BEFORE calling recorder.start.
        manifest.parts.push(PartRecord {
            index: part_index,
            file: file_name.clone(),
            origin: PartOrigin::Recorded,
            codec: Some(codec),
            sample_rate: 0,
            channels,
            duration_ms: 0,
            started_at: now,
            complete: false,
        });
        manifest.updated_at = now;
        if let Err(err) = self.store.save_manifest(&manifest) {
            log::warn!(
                "session {}: failed to save manifest before start: {err}",
                manifest.id.0
            );
            updates.push(SessionUpdate::Error(format!("세션 저장 실패: {err}")));
            return false;
        }

        let mut rec_cfg = RecorderConfig {
            source: self.cfg.record_source,
            channels,
            codec,
        };

        let mut used_flac_fallback = false;
        let orig_path = part_path.clone();
        let start_res = match self.recorder.start(&part_path, &rec_cfg) {
            Ok(()) => Ok(()),
            Err(err) if err.kind == AudioErrorKind::Unsupported && codec == AudioCodec::Flac => {
                used_flac_fallback = true;
                codec = AudioCodec::Wav;
                file_name = part_filename(part_index, codec);
                part_path = session_dir.join(&file_name);
                while part_path.exists() {
                    part_index = part_index.saturating_add(1);
                    file_name = part_filename(part_index, codec);
                    part_path = session_dir.join(&file_name);
                }
                rec_cfg.codec = codec;
                if let Some(last) = manifest.parts.last_mut() {
                    last.index = part_index;
                    last.file = file_name.clone();
                    last.codec = Some(codec);
                }
                manifest.updated_at = self.clock.now();
                let _ = self.store.save_manifest(&manifest);
                self.recorder.start(&part_path, &rec_cfg)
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
            if !part_path.exists() && !orig_path.exists() {
                manifest.parts.pop();
                manifest.updated_at = self.clock.now();
                let _ = self.store.save_manifest(&manifest);
            }
            let _ = self.refresh_summaries();
            updates.push(SessionUpdate::List(self.summaries.clone()));
            updates.push(SessionUpdate::Error(format!("녹음 시작 실패: {err}")));
            return false;
        }

        let level = self.recorder.level();
        let elapsed_ms = self.recorder.elapsed_ms();
        let active = ActiveRecording {
            manifest: manifest.clone(),
            part_index,
            part_path,
            last_elapsed_ms: elapsed_ms,
            last_emitted_sec: elapsed_ms / 1_000,
            last_emitted_level_bucket: level_bucket(level),
            last_emit_at: now,
        };
        let status = active.status(elapsed_ms, level);
        self.recording = Some(active);
        self.tap.begin_timeline(&self.store, &manifest.id);

        let _ = self.refresh_summaries();
        updates.push(SessionUpdate::Recording(status));
        updates.push(SessionUpdate::List(self.summaries.clone()));
        if used_flac_fallback && !self.flac_fallback_notified {
            self.flac_fallback_notified = true;
            updates.push(SessionUpdate::Notice(
                "FLAC 인코딩을 지원하지 않아 WAV 형식으로 녹음합니다.".to_string(),
            ));
        }
        true
    }

    fn stop_recording(&mut self, updates: &mut Vec<SessionUpdate>) {
        if self.recording.is_none() {
            return;
        }

        // R1-14: if the recorder already died asynchronously, finalize once with its single Error.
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
                updates.push(SessionUpdate::Error(format!("녹음 정지 오류: {err}")));
            }
        }

        rec.manifest.updated_at = now;
        if let Err(err) = self.store.save_manifest(&rec.manifest) {
            log::warn!(
                "session {}: failed to save manifest on stop: {err}",
                rec.manifest.id.0
            );
            updates.push(SessionUpdate::Error(format!("세션 저장 실패: {err}")));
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
            updates.push(SessionUpdate::Error(format!("녹음 오류: {err}")));
            return;
        }

        self.flush_pending_tap(updates);
        self.tap.clear_engine_map();

        let Some(mut rec) = self.recording.take() else {
            updates.push(SessionUpdate::Error(format!("녹음 오류: {err}")));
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
        updates.push(SessionUpdate::Error(format!("녹음 오류: {err}")));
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
                    updates.push(SessionUpdate::Error(format!("전사 파일 쓰기 실패: {err}")));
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
                speaker: None,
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
            updates.push(SessionUpdate::Error(format!("전사 저장 실패: {err}")));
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
        if manifest.parts.is_empty() {
            self.close_previous_for_failed_open(updates);
            updates.push(SessionUpdate::Error(
                "재생할 오디오 파트가 없는 세션입니다.".to_string(),
            ));
            return;
        }

        let mut part_paths = Vec::with_capacity(manifest.parts.len());
        for part in &manifest.parts {
            match self.store.checked_part_path(&manifest.id, part) {
                Some(path) if path.is_file() => part_paths.push(path),
                _ => {
                    self.close_previous_for_failed_open(updates);
                    updates.push(SessionUpdate::Error(
                        "원본 오디오 파일을 찾을 수 없습니다.".to_string(),
                    ));
                    return;
                }
            }
        }

        let closed_previous = if self.player_state.is_some() {
            self.close_player_internal(updates, false);
            true
        } else {
            false
        };

        let media_info = match self.player.load(&part_paths[0]) {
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
                updates.push(SessionUpdate::Error(format!("오디오 열기 실패: {err}")));
                return;
            }
        };

        let loaded = match self.store.load_transcript(&manifest.id) {
            Ok(res) => res,
            Err(err) => {
                log::warn!(
                    "session {}: failed to load transcript: {err}",
                    manifest.id.0
                );
                self.maybe_push_corrupt_notice(
                    Some("전사 파일을 읽지 못해 빈 전사로 엽니다.".to_string()),
                    updates,
                );
                crate::storage::TranscriptLoadResult::default()
            }
        };
        if loaded.skipped_lines > 0 {
            self.maybe_push_corrupt_notice(
                Some(format!(
                    "손상된 전사 줄 {}개를 건너뛰었습니다.",
                    loaded.skipped_lines
                )),
                updates,
            );
        }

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

    fn seek_to_cumulative(&mut self, target_ms: u64, updates: &mut Vec<SessionUpdate>) {
        let Some(state) = &mut self.player_state else {
            return;
        };

        let clamped = match state.total_duration_ms {
            Some(total) => target_ms.min(total),
            None => target_ms,
        };

        let eff = state.effective_part_durations();
        let (target_part_idx, local_offset) = resolve_part_and_offset(&eff, clamped);
        let was_playing = state.playing;
        let mut manifest_updated = false;

        if target_part_idx != state.current_part_idx {
            let Some(path) = state.part_paths.get(target_part_idx).cloned() else {
                return;
            };
            match self.player.load(&path) {
                Ok(info) => {
                    state.current_part_idx = target_part_idx;
                    state.current_part_max_pos_ms = 0;
                    manifest_updated = state.apply_loaded_media_info(
                        &self.store,
                        self.clock.as_ref(),
                        target_part_idx,
                        info,
                    );
                }
                Err(err) => {
                    self.sync_player_after_seek_error(updates, format!("파트 전환 실패: {err}"));
                    return;
                }
            }
        }

        if let Err(err) = self.player.seek_to(local_offset) {
            self.sync_player_after_seek_error(updates, format!("위치 이동 실패: {err}"));
            return;
        }

        if was_playing && !self.player.is_finished() {
            self.player.play();
        }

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
        let Some(state) = &mut self.player_state else {
            return;
        };
        let Some(line) = state.transcript.get(line_idx).cloned() else {
            return;
        };

        let target_part_idx = state
            .manifest
            .parts
            .iter()
            .position(|p| p.index == line.pos.part)
            .unwrap_or(0);
        let was_playing = state.playing;
        let mut manifest_updated = false;

        if target_part_idx != state.current_part_idx {
            let Some(path) = state.part_paths.get(target_part_idx).cloned() else {
                return;
            };
            match self.player.load(&path) {
                Ok(info) => {
                    state.current_part_idx = target_part_idx;
                    state.current_part_max_pos_ms = 0;
                    manifest_updated = state.apply_loaded_media_info(
                        &self.store,
                        self.clock.as_ref(),
                        target_part_idx,
                        info,
                    );
                }
                Err(err) => {
                    self.sync_player_after_seek_error(updates, format!("파트 전환 실패: {err}"));
                    return;
                }
            }
        }

        if let Err(err) = self.player.seek_to(line.pos.offset_ms) {
            self.sync_player_after_seek_error(updates, format!("문장 이동 실패: {err}"));
            return;
        }

        if was_playing && !self.player.is_finished() {
            self.player.play();
        }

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

    fn persist_last_open_dir(&self, file_path: &std::path::Path) {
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
            SessionCommand::SetMic(_) | SessionCommand::CycleMic => return Vec::new(),
            SessionCommand::ToggleRecording => {
                if self.recording.is_some() {
                    self.stop_recording(&mut updates);
                } else if self.player_state.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "재생 중에는 녹음할 수 없습니다".to_string(),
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
                        "다음 녹음에서 새 세션을 시작합니다.".to_string(),
                    ));
                }
            }
            SessionCommand::ContinueSession(id) => {
                if self.player_state.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "재생 중에는 녹음할 수 없습니다".to_string(),
                    ));
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(m) if m.is_external() => {
                        updates.push(SessionUpdate::Notice(
                            "외부 파일 세션에는 이어서 녹음할 수 없습니다.".to_string(),
                        ));
                        return updates;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        updates.push(SessionUpdate::Error(format!(
                            "세션을 찾을 수 없습니다: {err}"
                        )));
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
                        "세션 이름은 비워 둘 수 없습니다.".to_string(),
                    ));
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(mut manifest) => {
                        manifest.name = trimmed.to_string();
                        manifest.updated_at = self.clock.now();
                        if let Err(err) = self.store.save_manifest(&manifest) {
                            updates.push(SessionUpdate::Error(format!("이름 변경 실패: {err}")));
                            return updates;
                        }
                        if let Some(rec) = &mut self.recording {
                            if rec.manifest.id == id {
                                rec.manifest.name = trimmed.to_string();
                                updates.push(SessionUpdate::Recording(
                                    rec.status(self.recorder.elapsed_ms(), self.recorder.level()),
                                ));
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
                        updates.push(SessionUpdate::Error(format!("이름 변경 실패: {err}")));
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
                        "녹음 중이거나 재생 중인 세션은 휴지통으로 옮길 수 없습니다.".to_string(),
                    ));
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
                        updates.push(SessionUpdate::Error(format!("휴지통 이동 실패: {err}")));
                    }
                }
            }
            SessionCommand::OpenSession(id) => {
                if self.recording.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "녹음 중에는 재생할 수 없습니다".to_string(),
                    ));
                    return updates;
                }
                match self.store.load_manifest(&id) {
                    Ok(manifest) => self.open_manifest_in_player(manifest, false, &mut updates),
                    Err(err) => {
                        self.close_previous_for_failed_open(&mut updates);
                        updates.push(SessionUpdate::Error(format!("세션 열기 실패: {err}")));
                    }
                }
            }
            SessionCommand::OpenFile(path) => {
                if self.recording.is_some() {
                    updates.push(SessionUpdate::Notice(
                        "녹음 중에는 재생할 수 없습니다".to_string(),
                    ));
                    return updates;
                }
                let normalized = normalize_external_path(&path);
                if !normalized.is_file() {
                    self.close_previous_for_failed_open(&mut updates);
                    updates.push(SessionUpdate::Error(
                        "원본 오디오 파일을 찾을 수 없습니다.".to_string(),
                    ));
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
                        updates.push(SessionUpdate::Error(format!("외부 파일 열기 실패: {err}")));
                    }
                }
            }
            SessionCommand::ClosePlayer => {
                self.close_player_internal(&mut updates, true);
            }
            SessionCommand::PlayPause => {
                let Some(state) = &mut self.player_state else {
                    return updates;
                };
                let mut manifest_updated = false;
                if state.finished {
                    if state.current_part_idx != 0 {
                        if let Some(first) = state.part_paths.first().cloned() {
                            match self.player.load(&first) {
                                Ok(info) => {
                                    state.current_part_idx = 0;
                                    state.current_part_max_pos_ms = 0;
                                    manifest_updated = state.apply_loaded_media_info(
                                        &self.store,
                                        self.clock.as_ref(),
                                        0,
                                        info,
                                    );
                                }
                                Err(err) => {
                                    updates.push(SessionUpdate::Error(format!("재생 실패: {err}")));
                                    return updates;
                                }
                            }
                        }
                    }
                    let _ = self.player.seek_to(0);
                    self.player.play();
                    state.position_ms = 0;
                    state.finished = false;
                    state.playing = self.player.is_playing();
                } else if self.player.is_playing() {
                    self.player.pause();
                    state.playing = self.player.is_playing();
                } else {
                    self.player.play();
                    state.playing = self.player.is_playing();
                }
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
            SessionCommand::SeekBy(delta_ms) => {
                let Some(current) = self.player_state.as_ref().map(|p| p.position_ms) else {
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
                let line = TranscriptLine {
                    sentence: line_no,
                    pos: start_pos,
                    end_ms: Some(timeline_pos.offset_ms),
                    at: entry.at,
                    source: entry.source.clone(),
                    translation,
                    speaker: None,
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

        if let Some(err) = self.player.take_failure() {
            if self.player_state.is_some() {
                self.close_player_internal(&mut updates, true);
            }
            updates.push(SessionUpdate::Error(format!("재생 오류: {err}")));
        }

        let now = self.clock.now();

        if let Some(rec) = &mut self.recording {
            let elapsed_ms = self.recorder.elapsed_ms();
            let level = self.recorder.level();
            rec.last_elapsed_ms = elapsed_ms;

            let sec = elapsed_ms / 1_000;
            let bucket = level_bucket(level);
            let changed = sec != rec.last_emitted_sec || bucket != rec.last_emitted_level_bucket;
            let elapsed_wall = now.as_millis().saturating_sub(rec.last_emit_at.as_millis());
            let throttled = elapsed_wall > 0 && elapsed_wall < TICK_MIN_INTERVAL_MS;

            if changed && !throttled {
                rec.last_emitted_sec = sec;
                rec.last_emitted_level_bucket = bucket;
                rec.last_emit_at = now;
                updates.push(SessionUpdate::Recording(rec.status(elapsed_ms, level)));
            }
        }

        let mut list_needs_refresh = false;
        if let Some(state) = &mut self.player_state {
            let mut force_emit = false;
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
                    let next_idx = idx + 1;
                    let next_path = state.part_paths[next_idx].clone();
                    match self.player.load(&next_path) {
                        Ok(info) => {
                            state.current_part_idx = next_idx;
                            state.current_part_max_pos_ms = 0;
                            if state.apply_loaded_media_info(
                                &self.store,
                                self.clock.as_ref(),
                                next_idx,
                                info,
                            ) {
                                list_needs_refresh = true;
                            }
                            self.player.play();
                            state.finished = false;
                            force_emit = true;
                        }
                        Err(err) => {
                            state.playing = false;
                            state.finished = true;
                            updates
                                .push(SessionUpdate::Error(format!("다음 파트 열기 실패: {err}")));
                            force_emit = true;
                        }
                    }
                } else {
                    state.finished = true;
                    state.playing = false;
                    state.position_ms = state
                        .total_duration_ms
                        .unwrap_or_else(|| state.part_base_ms(idx).saturating_add(end_pos));
                    force_emit = true;
                }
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

        updates
    }

    fn wants_tick(&self) -> bool {
        // R1-3: judge solely by last-reported controller state so tick() can observe
        // part completion, finished, or async player failures even after player.is_playing() drops.
        self.recording.is_some()
            || self
                .player_state
                .as_ref()
                .is_some_and(|p| p.playing && !p.finished)
    }

    fn snapshot(&self) -> Vec<SessionUpdate> {
        let mut updates = vec![
            SessionUpdate::Mode(self.mode),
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

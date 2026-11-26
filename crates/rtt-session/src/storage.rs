//! Session folder layout, manifest persistence, JSONL/TXT transcripts, Trash, and S-8 recovery.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::Timestamp;
use rtt_session_core::{
    AudioCodec, AudioPos, PartOrigin, SessionId, SessionSummary, Speaker, TranscriptLine,
};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, UtcOffset};

use crate::media_probe::probe_audio_file;
use crate::SessionError;

/// Current on-disk `session.json` schema version (S-3).
pub const MANIFEST_VERSION: u32 = 1;

static STORAGE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Persisted session manifest stored at `<sessions_dir>/<id>/session.json` (S-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionManifest {
    /// Manifest format version (currently `1`).
    pub version: u32,
    /// Session identifier matching its directory name.
    pub id: SessionId,
    /// User-visible session name.
    pub name: String,
    /// Creation timestamp (UTC).
    pub created_at: Timestamp,
    /// Last modification timestamp (UTC).
    pub updated_at: Timestamp,
    /// Ordered list of audio parts belonging to this session.
    #[serde(default)]
    pub parts: Vec<PartRecord>,
}

impl SessionManifest {
    /// Returns `true` if any part references an external audio file.
    #[must_use]
    pub fn is_external(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p.origin, PartOrigin::External { .. }))
    }

    /// Returns the next 1-based part index based on manifest records alone.
    #[must_use]
    pub fn next_part_index(&self) -> u32 {
        self.parts
            .iter()
            .map(|p| p.index)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Computes cumulative milliseconds from the start of the session for `pos`.
    #[must_use]
    pub fn cumulative_ms(&self, pos: AudioPos) -> u64 {
        let prior_ms: u64 = self
            .parts
            .iter()
            .filter(|p| p.index < pos.part)
            .map(|p| p.duration_ms)
            .fold(0u64, u64::saturating_add);
        prior_ms.saturating_add(pos.offset_ms)
    }

    /// Computes cumulative milliseconds using `effective_part_durations` (aligned with `self.parts`)
    /// so zero-duration parts never cause later parts to move backwards (R1-7).
    #[must_use]
    pub fn cumulative_ms_with_durations(
        &self,
        pos: AudioPos,
        effective_part_durations: &[u64],
    ) -> u64 {
        let prior_ms: u64 = self
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.index < pos.part)
            .map(|(idx, p)| {
                effective_part_durations
                    .get(idx)
                    .copied()
                    .unwrap_or(p.duration_ms)
                    .max(p.duration_ms)
            })
            .fold(0u64, u64::saturating_add);
        prior_ms.saturating_add(pos.offset_ms)
    }

    /// Returns the total known duration across all parts in milliseconds.
    #[must_use]
    pub fn total_duration_ms(&self) -> u64 {
        self.parts
            .iter()
            .map(|p| p.duration_ms)
            .fold(0u64, u64::saturating_add)
    }
}

/// Computes per-part effective durations (aligned with `manifest.parts`) that incorporate both
/// recorded manifest durations and transcript line extents, preventing backward jumps when a
/// part has `duration_ms == 0` (R1-7).
#[must_use]
pub(crate) fn effective_part_durations_from_lines(
    manifest: &SessionManifest,
    lines: &[TranscriptLine],
) -> Vec<u64> {
    let mut max_line_ms: HashMap<u32, u64> = HashMap::new();
    for line in lines {
        let extent = line
            .end_ms
            .unwrap_or(line.pos.offset_ms)
            .max(line.pos.offset_ms);
        let entry = max_line_ms.entry(line.pos.part).or_insert(0);
        if extent > *entry {
            *entry = extent;
        }
    }
    manifest
        .parts
        .iter()
        .map(|part| {
            if part.duration_ms > 0 {
                part.duration_ms
            } else {
                max_line_ms.get(&part.index).copied().unwrap_or(0)
            }
        })
        .collect()
}

/// Microphone track recorded alongside a part (optional in `session.json`, mic-plan 3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicTrackRecord {
    /// File name inside the session directory, e.g. `part-001.mic.flac`.
    pub file: String,
    /// Codec written to the microphone track file.
    pub codec: AudioCodec,
    /// Sample rate in Hz (`0` until finalized or probed).
    pub sample_rate: u32,
    /// Channel count (`1`).
    pub channels: u16,
    /// Track duration in milliseconds (`0` until finalized or probed).
    pub duration_ms: u64,
    /// Microphone start minus system start (ms), measured around the two `start` calls.
    pub offset_ms: i64,
    /// `false` while recording is in progress or crashed before stop; `true` once finalized.
    pub complete: bool,
}

/// One audio part entry inside `session.json` (S-3, mic-plan 3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRecord {
    /// 1-based part index.
    pub index: u32,
    /// File name inside the session directory (or basename for external files).
    pub file: String,
    /// Whether the part was recorded by RTT or references an external file.
    pub origin: PartOrigin,
    /// Recorded audio codec (`Some(Flac|Wav)` for recorded parts; optional for external formats).
    #[serde(default)]
    pub codec: Option<AudioCodec>,
    /// Sample rate in Hz (`0` until finalized or probed).
    pub sample_rate: u32,
    /// Channel count (`0` until finalized or probed).
    pub channels: u16,
    /// Part duration in milliseconds (`0` until finalized or probed).
    pub duration_ms: u64,
    /// UTC timestamp when this part started.
    pub started_at: Timestamp,
    /// `false` while recording is in progress or crashed before stop; `true` once finalized.
    pub complete: bool,
    /// Optional microphone track recorded alongside this part (`None` omits `"mic"` in JSON).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<MicTrackRecord>,
}

/// Result of loading `<session_dir>/transcript.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptLoadResult {
    /// Deduplicated transcript lines sorted by `(part, offset_ms, sentence)`.
    pub lines: Vec<TranscriptLine>,
    /// Number of malformed JSONL or invalid UTF-8 lines skipped.
    pub skipped_lines: usize,
}

/// Result of scanning (and optionally recovering) `sessions_dir`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanResult {
    /// Valid sessions ordered newest-first.
    pub summaries: Vec<SessionSummary>,
    /// Optional single user notice summarizing any corrupt manifests or JSONL lines (S-8).
    pub notice: Option<String>,
    /// Number of corrupt `session.json` files skipped.
    pub corrupt_manifests: usize,
    /// Total corrupt `transcript.jsonl` lines skipped across sessions.
    pub corrupt_transcript_lines: usize,
    /// Number of incomplete parts whose duration was recovered on startup.
    pub recovered_parts: usize,
}

/// Validates that a session folder identifier is a safe single path component with no
/// separators, drive prefixes, leading dot, or `..` traversal (R1-9).
#[must_use]
pub fn is_valid_session_id(id: &str) -> bool {
    if id.is_empty() || id.starts_with('.') || id.contains("..") {
        return false;
    }
    if id.contains('/') || id.contains('\\') || id.contains('\0') || id.contains(':') {
        return false;
    }
    let mut comps = Path::new(id).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn is_safe_recorded_filename(name: &str) -> bool {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains(':')
        || name.contains("..")
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Disk persistence manager for all sessions under a `sessions_dir`.
#[derive(Debug, Clone)]
pub struct SessionStore {
    sessions_dir: PathBuf,
    utc_offset: UtcOffset,
}

impl SessionStore {
    /// Creates a new [`SessionStore`] rooted at `sessions_dir` using `utc_offset` for folder IDs.
    #[must_use]
    pub fn new(sessions_dir: impl Into<PathBuf>, utc_offset: UtcOffset) -> Self {
        Self {
            sessions_dir: sessions_dir.into(),
            utc_offset,
        }
    }

    /// Returns the root sessions directory path.
    #[must_use]
    pub fn sessions_dir(&self) -> &Path {
        &self.sessions_dir
    }

    /// Returns the local UTC offset used when formatting new session folder names.
    #[must_use]
    pub fn utc_offset(&self) -> UtcOffset {
        self.utc_offset
    }

    /// Returns the directory path for a given session ID.
    ///
    /// Callers performing filesystem writes should prefer validated store methods.
    #[must_use]
    pub fn session_dir(&self, id: &SessionId) -> PathBuf {
        self.sessions_dir.join(&id.0)
    }

    /// Validates `id` (R1-9) and returns its confined directory path inside `sessions_dir`.
    pub fn validated_session_dir(&self, id: &SessionId) -> Result<PathBuf, SessionError> {
        if !is_valid_session_id(&id.0) {
            return Err(SessionError::InvalidSessionId);
        }
        Ok(self.sessions_dir.join(&id.0))
    }

    /// Resolves the on-disk audio file path for `part` inside session `id`.
    ///
    /// Returns `None` if `id` is invalid or a `Recorded` part filename attempts path traversal (R1-9).
    #[must_use]
    pub fn checked_part_path(&self, id: &SessionId, part: &PartRecord) -> Option<PathBuf> {
        let dir = self.validated_session_dir(id).ok()?;
        match &part.origin {
            PartOrigin::Recorded => {
                if !is_safe_recorded_filename(&part.file) {
                    return None;
                }
                Some(dir.join(&part.file))
            }
            PartOrigin::External { path } => Some(path.clone()),
        }
    }

    /// Resolves the on-disk microphone track path for `mic` inside session `id` (R1-9, MS-8).
    ///
    /// Returns `None` if `id` is invalid or `mic.file` attempts path traversal.
    #[must_use]
    pub fn checked_mic_path(&self, id: &SessionId, mic: &MicTrackRecord) -> Option<PathBuf> {
        let dir = self.validated_session_dir(id).ok()?;
        if !is_safe_recorded_filename(&mic.file) {
            return None;
        }
        Some(dir.join(&mic.file))
    }

    /// Resolves the on-disk audio file path for `part` inside session `id`.
    #[must_use]
    pub fn part_path(&self, id: &SessionId, part: &PartRecord) -> PathBuf {
        match &part.origin {
            PartOrigin::Recorded => self.session_dir(id).join(&part.file),
            PartOrigin::External { path } => path.clone(),
        }
    }

    /// Computes the next safe 1-based part number as
    /// `max(manifest max index, max part-NNN.* on disk) + 1` (R1-11).
    pub fn next_part_index_safe(&self, manifest: &SessionManifest) -> Result<u32, SessionError> {
        let dir = self.validated_session_dir(&manifest.id)?;
        let manifest_max = manifest.parts.iter().map(|p| p.index).max().unwrap_or(0);
        let mut disk_max = 0u32;

        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if let Some(n) = parse_part_filename_index(name) {
                        disk_max = disk_max.max(n);
                    }
                }
            }
        }

        Ok(manifest_max.max(disk_max).saturating_add(1))
    }

    /// Creates a new uniquely named session directory (`YYYYMMDD-HHMMSS` with `-2`, `-3`, ...
    /// suffix on collision) and writes its initial `session.json` manifest (S-1, S-3).
    pub fn create_session(
        &self,
        now: Timestamp,
        name: Option<&str>,
    ) -> Result<SessionManifest, SessionError> {
        fs::create_dir_all(&self.sessions_dir).map_err(|source| SessionError::Io {
            op: "create_dir_all(sessions_dir)",
            source,
        })?;

        let base = format_session_id_base(now, self.utc_offset);
        let mut suffix: u32 = 1;
        let id = loop {
            let candidate = if suffix == 1 {
                base.clone()
            } else {
                format!("{base}-{suffix}")
            };
            let dir = self.sessions_dir.join(&candidate);
            match fs::create_dir(&dir) {
                Ok(()) => break SessionId(candidate),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    suffix = suffix.saturating_add(1);
                }
                Err(source) => {
                    return Err(SessionError::Io {
                        op: "create_dir(session)",
                        source,
                    });
                }
            }
        };

        let display_name = match name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => id.0.clone(),
        };

        let manifest = SessionManifest {
            version: MANIFEST_VERSION,
            id,
            name: display_name,
            created_at: now,
            updated_at: now,
            parts: Vec::new(),
        };
        self.save_manifest(&manifest)?;
        Ok(manifest)
    }

    /// Atomically persists `manifest` to `<sessions_dir>/<id>/session.json` via temp file + rename (S-3, R1-9).
    pub fn save_manifest(&self, manifest: &SessionManifest) -> Result<(), SessionError> {
        let dir = self.validated_session_dir(&manifest.id)?;
        fs::create_dir_all(&dir).map_err(|source| SessionError::Io {
            op: "create_dir_all(session)",
            source,
        })?;
        let serialized = serde_json::to_string_pretty(manifest)?;
        let mut payload = serialized.into_bytes();
        payload.push(b'\n');
        atomic_write_bytes(&dir, "session.json", &payload)
    }

    /// Loads `<sessions_dir>/<id>/session.json` and enforces `manifest.id == id` (folder name, R1-9).
    pub fn load_manifest(&self, id: &SessionId) -> Result<SessionManifest, SessionError> {
        let dir = self.validated_session_dir(id)?;
        let path = dir.join("session.json");
        let raw = fs::read_to_string(&path).map_err(|source| {
            if source.kind() == ErrorKind::NotFound {
                SessionError::NotFound(id.clone())
            } else {
                SessionError::Io {
                    op: "read(session.json)",
                    source,
                }
            }
        })?;
        let mut manifest: SessionManifest = serde_json::from_str(&raw)?;
        // R1-9: folder name is authoritative over any `id` written inside session.json.
        manifest.id = id.clone();
        Ok(manifest)
    }

    /// Appends a single [`TranscriptLine`] to `<session_dir>/transcript.jsonl` and flushes (S-4, R1-9).
    pub fn append_transcript_line(
        &self,
        id: &SessionId,
        line: &TranscriptLine,
    ) -> Result<(), SessionError> {
        let dir = self.validated_session_dir(id)?;
        fs::create_dir_all(&dir).map_err(|source| SessionError::Io {
            op: "create_dir_all(session)",
            source,
        })?;
        let path = dir.join("transcript.jsonl");
        let encoded = serde_json::to_string(line)?;

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|source| SessionError::Io {
                op: "open(transcript.jsonl)",
                source,
            })?;
        writeln!(file, "{encoded}").map_err(|source| SessionError::Io {
            op: "write(transcript.jsonl)",
            source,
        })?;
        file.flush().map_err(|source| SessionError::Io {
            op: "flush(transcript.jsonl)",
            source,
        })?;
        Ok(())
    }

    /// Reads `<session_dir>/transcript.jsonl` byte-line by byte-line, skipping invalid UTF-8 or
    /// malformed JSON lines individually, deduplicating by `sentence` (last wins), and sorting
    /// by `(part, offset_ms, sentence)` (S-4, R1-8, R1-9).
    pub fn load_transcript(&self, id: &SessionId) -> Result<TranscriptLoadResult, SessionError> {
        let dir = self.validated_session_dir(id)?;
        let path = dir.join("transcript.jsonl");
        let file = match File::open(&path) {
            Ok(f) => f,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(TranscriptLoadResult::default());
            }
            Err(source) => {
                return Err(SessionError::Io {
                    op: "open(transcript.jsonl)",
                    source,
                });
            }
        };

        let mut reader = BufReader::new(file);
        let mut by_sentence: HashMap<u64, TranscriptLine> = HashMap::new();
        let mut skipped_lines = 0usize;
        let mut raw_buf = Vec::new();

        loop {
            raw_buf.clear();
            let n = reader
                .read_until(b'\n', &mut raw_buf)
                .map_err(|source| SessionError::Io {
                    op: "read_until(transcript.jsonl)",
                    source,
                })?;
            if n == 0 {
                break;
            }
            while matches!(raw_buf.last(), Some(b'\n' | b'\r')) {
                raw_buf.pop();
            }
            if raw_buf.is_empty() {
                continue;
            }
            let Ok(line_str) = std::str::from_utf8(&raw_buf) else {
                skipped_lines += 1;
                continue;
            };
            let trimmed = line_str.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<TranscriptLine>(trimmed) {
                Ok(parsed) => {
                    by_sentence.insert(parsed.sentence, parsed);
                }
                Err(_) => {
                    skipped_lines += 1;
                }
            }
        }

        if skipped_lines > 0 {
            log::warn!(
                "session {}: skipped {} corrupt transcript.jsonl lines",
                id.0,
                skipped_lines
            );
        }

        let mut lines: Vec<TranscriptLine> = by_sentence.into_values().collect();
        sort_transcript_lines(&mut lines);
        Ok(TranscriptLoadResult {
            lines,
            skipped_lines,
        })
    }

    /// Regenerates `<session_dir>/transcript.txt` atomically from `manifest` and `lines` (S-5, R1-9).
    pub fn write_transcript_txt(
        &self,
        manifest: &SessionManifest,
        lines: &[TranscriptLine],
    ) -> Result<(), SessionError> {
        let dir = self.validated_session_dir(&manifest.id)?;
        fs::create_dir_all(&dir).map_err(|source| SessionError::Io {
            op: "create_dir_all(session)",
            source,
        })?;
        let text = format_transcript_txt(manifest, lines);
        atomic_write_bytes(&dir, "transcript.txt", text.as_bytes())
    }

    /// Moves a session directory into `<sessions_dir>/.trash/<id>-<unix_secs>` without deleting (S-6, R1-9).
    pub fn trash_session(&self, id: &SessionId, now: Timestamp) -> Result<PathBuf, SessionError> {
        let src = self.validated_session_dir(id)?;
        if !src.is_dir() {
            return Err(SessionError::NotFound(id.clone()));
        }

        let trash_dir = self.sessions_dir.join(".trash");
        fs::create_dir_all(&trash_dir).map_err(|source| SessionError::Io {
            op: "create_dir_all(.trash)",
            source,
        })?;

        let unix_secs = now.as_millis().div_euclid(1_000).max(0);
        let base_name = format!("{}-{unix_secs}", id.0);
        let mut dest = trash_dir.join(&base_name);
        let mut suffix = 2u32;
        while dest.exists() {
            dest = trash_dir.join(format!("{base_name}-{suffix}"));
            suffix = suffix.saturating_add(1);
        }

        fs::rename(&src, &dest).map_err(|source| SessionError::Io {
            op: "rename(trash_session)",
            source,
        })?;
        log::info!("moved session {} to .trash", id.0);
        Ok(dest)
    }

    /// Finds an existing external session matching `raw_path`, or creates a new one without
    /// copying the audio file (S-7).
    ///
    /// Returns `(manifest, created)`.
    pub fn find_or_create_external_session(
        &self,
        raw_path: &Path,
        now: Timestamp,
    ) -> Result<(SessionManifest, bool), SessionError> {
        let normalized = normalize_external_path(raw_path);
        if let Some(existing) = self.find_external_session(&normalized) {
            return Ok((existing, false));
        }

        let display_name = normalized
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned);
        let file_name = normalized
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();

        let mut manifest = self.create_session(now, display_name.as_deref())?;
        manifest.parts.push(PartRecord {
            index: 1,
            file: file_name,
            origin: PartOrigin::External {
                path: normalized.clone(),
            },
            codec: codec_from_extension(&normalized),
            sample_rate: 0,
            channels: 0,
            duration_ms: 0,
            started_at: now,
            complete: true,
            mic: None,
        });
        manifest.updated_at = now;
        self.save_manifest(&manifest)?;
        Ok((manifest, true))
    }

    /// Searches existing sessions for an external session pointing to `normalized_path` (S-7, R1-9).
    #[must_use]
    pub fn find_external_session(&self, normalized_path: &Path) -> Option<SessionManifest> {
        let entries = fs::read_dir(&self.sessions_dir).ok()?;
        let mut matched: Option<SessionManifest> = None;

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(folder_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_valid_session_id(folder_name) {
                continue;
            }
            let manifest_path = path.join("session.json");
            let Ok(raw) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(mut manifest) = serde_json::from_str::<SessionManifest>(&raw) else {
                continue;
            };
            manifest.id = SessionId(folder_name.to_string());

            let matches_path = manifest.parts.iter().any(|part| match &part.origin {
                PartOrigin::External { path: ext_path } => {
                    external_paths_equal(ext_path, normalized_path)
                }
                PartOrigin::Recorded => false,
            });
            if matches_path {
                let replace = matched
                    .as_ref()
                    .is_none_or(|prev| manifest.created_at < prev.created_at);
                if replace {
                    matched = Some(manifest);
                }
            }
        }

        matched
    }

    /// Scans `sessions_dir` and builds summaries sorted newest-first.
    ///
    /// When `recover_incomplete` is `true`:
    /// - Parts with `complete: false` whose files exist on disk are probed for audio duration and
    ///   updated in `session.json` without deleting any user files (S-8).
    /// - Sessions missing `transcript.txt` but having lines in `transcript.jsonl` have
    ///   `transcript.txt` generated (R1-6).
    #[must_use]
    pub fn scan_sessions(&self, recover_incomplete: bool) -> ScanResult {
        let dir_iter = match fs::read_dir(&self.sessions_dir) {
            Ok(it) => it,
            Err(err) if err.kind() == ErrorKind::NotFound => return ScanResult::default(),
            Err(err) => {
                log::warn!("failed to read sessions_dir (kind={:?})", err.kind());
                return ScanResult {
                    summaries: Vec::new(),
                    notice: Some("Could not read the sessions folder.".to_string()),
                    corrupt_manifests: 0,
                    corrupt_transcript_lines: 0,
                    recovered_parts: 0,
                };
            }
        };

        let mut summaries = Vec::new();
        let mut corrupt_manifests = 0usize;
        let mut corrupt_transcript_lines = 0usize;
        let mut recovered_parts = 0usize;

        for entry in dir_iter.flatten() {
            let dir_path = entry.path();
            if !dir_path.is_dir() {
                continue;
            }
            let Some(folder_name) = dir_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_valid_session_id(folder_name) {
                continue;
            }
            let folder_id = SessionId(folder_name.to_string());

            let manifest_path = dir_path.join("session.json");
            let raw = match fs::read_to_string(&manifest_path) {
                Ok(s) => s,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(_) => {
                    corrupt_manifests += 1;
                    continue;
                }
            };
            let mut manifest = match serde_json::from_str::<SessionManifest>(&raw) {
                Ok(mut m) => {
                    // R1-9: always use the scanned folder name as session ID.
                    m.id = folder_id.clone();
                    m
                }
                Err(_) => {
                    corrupt_manifests += 1;
                    continue;
                }
            };

            if recover_incomplete {
                let mut changed = false;
                for part in &mut manifest.parts {
                    if !part.complete {
                        let Some(audio_path) = self.checked_part_path(&folder_id, part) else {
                            continue;
                        };
                        if audio_path.is_file() {
                            if let Some(probed) = probe_audio_file(&audio_path) {
                                part.duration_ms = probed.duration_ms;
                                if part.sample_rate == 0 {
                                    part.sample_rate = probed.sample_rate;
                                }
                                if part.channels == 0 {
                                    part.channels = probed.channels;
                                }
                                part.complete = true;
                                changed = true;
                                recovered_parts += 1;
                            }
                        }
                    }
                    // MS-13: recover incomplete microphone tracks with the same rules.
                    if let Some(mic) = &mut part.mic {
                        if !mic.complete {
                            if let Some(mic_path) = self.checked_mic_path(&folder_id, mic) {
                                if mic_path.is_file() {
                                    if let Some(probed) = probe_audio_file(&mic_path) {
                                        mic.duration_ms = probed.duration_ms;
                                        if mic.sample_rate == 0 {
                                            mic.sample_rate = probed.sample_rate;
                                        }
                                        if mic.channels == 0 {
                                            mic.channels = probed.channels;
                                        }
                                        mic.complete = true;
                                        changed = true;
                                        recovered_parts += 1;
                                    }
                                }
                            }
                        }
                    }
                }
                if changed {
                    if let Err(err) = self.save_manifest(&manifest) {
                        log::warn!(
                            "session {}: failed to save recovered manifest: {err}",
                            manifest.id.0
                        );
                    } else {
                        log::info!(
                            "session {}: recovered incomplete part metadata",
                            manifest.id.0
                        );
                    }
                }
            }

            let loaded_transcript = match self.load_transcript(&folder_id) {
                Ok(res) => {
                    corrupt_transcript_lines += res.skipped_lines;
                    res
                }
                Err(_) => {
                    corrupt_transcript_lines += 1;
                    TranscriptLoadResult::default()
                }
            };

            // R1-6: during startup recovery, create transcript.txt if missing and jsonl has lines.
            if recover_incomplete
                && !loaded_transcript.lines.is_empty()
                && !dir_path.join("transcript.txt").exists()
            {
                if let Err(err) = self.write_transcript_txt(&manifest, &loaded_transcript.lines) {
                    log::warn!(
                        "session {}: failed to create missing transcript.txt on startup: {err}",
                        manifest.id.0
                    );
                }
            }

            let lines_count = u32::try_from(loaded_transcript.lines.len()).unwrap_or(u32::MAX);
            let has_translation = loaded_transcript
                .lines
                .iter()
                .any(|l| l.translation.as_deref().is_some_and(|t| !t.is_empty()));

            let external = manifest.is_external();
            let missing_media = !manifest.parts.is_empty()
                && manifest.parts.iter().any(|p| {
                    self.checked_part_path(&folder_id, p)
                        .is_none_or(|path| !path.is_file())
                });

            summaries.push(SessionSummary {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                created_at: manifest.created_at,
                total_duration_ms: manifest.total_duration_ms(),
                parts: u32::try_from(manifest.parts.len()).unwrap_or(u32::MAX),
                lines: lines_count,
                has_translation,
                external,
                missing_media,
            });
        }

        // Newest first (section 3 List contract).
        summaries.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });

        let notice = if corrupt_manifests > 0 || corrupt_transcript_lines > 0 {
            log::warn!(
                "session scan skipped {} corrupt manifests and {} corrupt transcript lines",
                corrupt_manifests,
                corrupt_transcript_lines
            );
            Some(format!(
                "Skipped {corrupt_manifests} corrupted session manifests or {corrupt_transcript_lines} corrupted transcript lines."
            ))
        } else {
            None
        };

        ScanResult {
            summaries,
            notice,
            corrupt_manifests,
            corrupt_transcript_lines,
            recovered_parts,
        }
    }
}

/// Parses a part number from filenames of the form `part-<digits>.<ext>` (R1-11).
fn parse_part_filename_index(file_name: &str) -> Option<u32> {
    let rest = file_name.strip_prefix("part-")?;
    let (digits, _ext) = rest.split_once('.')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

/// Formats `at` in `offset` as `YYYYMMDD-HHMMSS` for session folder IDs (S-1).
#[must_use]
pub fn format_session_id_base(at: Timestamp, offset: UtcOffset) -> String {
    let nanos = i128::from(at.as_millis()).saturating_mul(1_000_000);
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset);
    let date = dt.date();
    let time = dt.time();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day(),
        time.hour(),
        time.minute(),
        time.second()
    )
}

/// Builds the part filename for `index` and `codec` (e.g. `part-001.flac`, S-2).
#[must_use]
pub fn part_filename(index: u32, codec: AudioCodec) -> String {
    let ext = match codec {
        AudioCodec::Flac => "flac",
        AudioCodec::Wav => "wav",
    };
    format!("part-{index:03}.{ext}")
}

/// Builds the microphone track filename for `index` and `codec` (e.g. `part-001.mic.flac`, 3.3).
#[must_use]
pub fn mic_part_filename(index: u32, codec: AudioCodec) -> String {
    let ext = match codec {
        AudioCodec::Flac => "flac",
        AudioCodec::Wav => "wav",
    };
    format!("part-{index:03}.mic.{ext}")
}

/// Sorts transcript lines in canonical `(part, offset_ms, sentence)` order (S-4).
pub fn sort_transcript_lines(lines: &mut [TranscriptLine]) {
    lines.sort_by_key(|l| (l.pos.part, l.pos.offset_ms, l.sentence));
}

/// Inserts or replaces a [`TranscriptLine`] by `sentence` while keeping canonical sort order.
pub fn upsert_transcript_line(lines: &mut Vec<TranscriptLine>, line: TranscriptLine) {
    if let Some(existing) = lines.iter_mut().find(|l| l.sentence == line.sentence) {
        *existing = line;
    } else {
        lines.push(line);
    }
    sort_transcript_lines(lines);
}

/// Formats a session's transcript into the human-readable `transcript.txt` layout (S-5).
#[must_use]
pub fn format_transcript_txt(manifest: &SessionManifest, lines: &[TranscriptLine]) -> String {
    if lines.is_empty() {
        return String::new();
    }

    let mut sorted = lines.to_vec();
    sort_transcript_lines(&mut sorted);
    let effective_durations = effective_part_durations_from_lines(manifest, &sorted);

    let multi_part = manifest.parts.len() >= 2 || sorted.iter().any(|l| l.pos.part >= 2);
    let mut out = String::new();
    let mut last_part = 1u32;

    for (idx, line) in sorted.iter().enumerate() {
        if multi_part && line.pos.part != last_part && line.pos.part >= 2 {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "--- part {} ---", line.pos.part);
            out.push('\n');
            last_part = line.pos.part;
        } else if idx > 0 {
            out.push('\n');
        }

        let cum_ms = manifest.cumulative_ms_with_durations(line.pos, &effective_durations);
        let total_secs = cum_ms / 1_000;
        let hours = total_secs / 3_600;
        let mins = (total_secs % 3_600) / 60;
        let secs = total_secs % 60;
        let speaker_prefix = match line.speaker {
            Some(Speaker::Them) => "Them: ",
            Some(Speaker::Me) => "Me: ",
            Some(Speaker::Unknown) => "Unknown: ",
            None => "",
        };
        let _ = writeln!(
            out,
            "[{hours:02}:{mins:02}:{secs:02}] {speaker_prefix}{}",
            line.source
        );
        if let Some(tr) = line.translation.as_deref().filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "{tr}");
        }
    }

    out
}

/// Resolves an external audio file path to an absolute normalized form (stripping Windows `\\?\`).
#[must_use]
pub fn normalize_external_path(path: &Path) -> PathBuf {
    let resolved = match fs::canonicalize(path) {
        Ok(canon) => canon,
        Err(_) => {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(path))
                    .unwrap_or_else(|_| path.to_path_buf())
            }
        }
    };
    strip_windows_verbatim(resolved)
}

/// Compares two external file paths for identity (case-insensitive and separator-normalized on Windows).
#[must_use]
pub fn external_paths_equal(a: &Path, b: &Path) -> bool {
    let norm_a = normalize_external_path(a);
    let norm_b = normalize_external_path(b);
    #[cfg(windows)]
    {
        let sa = norm_a.to_string_lossy().replace('/', "\\").to_lowercase();
        let sb = norm_b.to_string_lossy().replace('/', "\\").to_lowercase();
        sa == sb
    }
    #[cfg(not(windows))]
    {
        norm_a == norm_b
    }
}

fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
        path
    }
    #[cfg(not(windows))]
    {
        path
    }
}

fn codec_from_extension(path: &Path) -> Option<AudioCodec> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "flac" => Some(AudioCodec::Flac),
        "wav" => Some(AudioCodec::Wav),
        _ => None,
    }
}

fn atomic_write_bytes(dir: &Path, file_name: &str, bytes: &[u8]) -> Result<(), SessionError> {
    let seq = STORAGE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    let final_path = dir.join(file_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::Io {
            op: "write(tmp)",
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::Io {
            op: "rename(atomic)",
            source,
        });
    }

    Ok(())
}

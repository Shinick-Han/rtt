//! Core P-L1 measurement logic, JSONL reporting, registry restore guard, and dry-run backend
//! (`lang-plan` section 4.6 & P-T1).

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtt_captions::preprocess::is_idle_guidance_text;
use rtt_core::{CaptionLocale, StopToken};
use serde::{Deserialize, Serialize};

/// Pass threshold for Check 3 median restart latency (ms) (`lang-plan` 4.6).
pub const MAX_MEDIAN_RESTART_MS: u64 = 5_000;

/// Default backup file in the OS temporary directory used to recover `CaptionLanguage`
/// even if the live process is abruptly terminated.
#[must_use]
pub fn default_backup_path() -> PathBuf {
    std::env::temp_dir().join("rtt-lc-lang-backup.txt")
}

/// Default JSONL output path in the OS temporary directory.
#[must_use]
pub fn default_output_path(dry: bool) -> PathBuf {
    let mode = if dry { "dry" } else { "live" };
    let ts = now_epoch_ms();
    std::env::temp_dir().join(format!("rtt-p-l1-{mode}-{ts}-{}.jsonl", std::process::id()))
}

/// Returns current Unix epoch milliseconds.
#[must_use]
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Configuration for running the P-L1 probe.
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    /// Run against an in-memory fake backend without touching the registry or Live Captions.
    pub dry: bool,
    /// Path to write the JSONL log (defaults to OS temp directory).
    pub output_path: PathBuf,
    /// Number of close -> write -> launch timing rounds for Check 3 (default: 5).
    pub rounds: usize,
    /// Duration to wait in Check 2 after editing the registry while Live Captions is running.
    pub live_edit_wait: Duration,
    /// Timeout waiting for Live Captions startup guidance banner per launch.
    pub launch_timeout: Duration,
    /// Optional backup file path (used only in live mode).
    pub backup_path: Option<PathBuf>,
}

impl ProbeConfig {
    /// Builds default configuration for either `--dry` or live mode.
    #[must_use]
    pub fn defaults(dry: bool) -> Self {
        Self {
            dry,
            output_path: default_output_path(dry),
            rounds: 5,
            live_edit_wait: if dry {
                Duration::from_millis(0)
            } else {
                Duration::from_secs(5)
            },
            launch_timeout: Duration::from_secs(15),
            backup_path: if dry {
                None
            } else {
                Some(default_backup_path())
            },
        }
    }
}

/// Window rectangle and visibility observation for Check 4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSample {
    /// Probe phase in which the sample was taken.
    pub phase: String,
    /// Left coordinate in virtual screen pixels.
    pub left: i32,
    /// Top coordinate in virtual screen pixels.
    pub top: i32,
    /// Right coordinate in virtual screen pixels.
    pub right: i32,
    /// Bottom coordinate in virtual screen pixels.
    pub bottom: i32,
    /// `IsWindowVisible(hwnd)`.
    pub visible: bool,
    /// `IsIconic(hwnd)` (minimized).
    pub iconic: bool,
    /// `true` iff the window is visible, non-iconic, non-empty, and intersects the virtual screen.
    pub onscreen: bool,
}

/// Outcome of launching Live Captions and waiting for its startup guidance banner.
#[derive(Debug, Clone)]
pub struct LaunchObservation {
    /// Guidance banner text read from `ReadyToCaptionTextBlock` (or idle guidance in `CaptionsTextBlock`).
    pub guidance: Option<String>,
    /// Elapsed milliseconds from start of launch/switch cycle until guidance appeared.
    pub elapsed_ms: u64,
    /// Window position samples captured during launch and hiding.
    pub window_samples: Vec<WindowSample>,
}

/// Abstraction over real Windows Live Captions + Registry or a deterministic fake (`--dry`).
pub trait ProbeBackend {
    /// Reads `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage` (`None` if absent).
    fn read_registry(&self) -> Result<Option<String>, String>;

    /// Writes `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage` as `REG_SZ`.
    fn write_registry(&self, tag: &str) -> Result<(), String>;

    /// Deletes `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`.
    fn delete_registry(&self) -> Result<(), String>;

    /// Returns `true` if a `LiveCaptionsDesktopWindow` is currently present on the desktop.
    fn is_live_captions_running(&self) -> bool;

    /// Launches Live Captions, applies RTT's hidden state, and waits for startup guidance text.
    fn launch_and_wait_guidance(
        &mut self,
        phase: &str,
        timeout: Duration,
        stop: &StopToken,
    ) -> Result<LaunchObservation, String>;

    /// Reads the current guidance banner (never returns spoken caption text).
    fn read_guidance(&mut self) -> Result<Option<String>, String>;

    /// Samples the current Live Captions window position for Check 4.
    fn sample_window_position(&mut self, phase: &str) -> Option<WindowSample>;

    /// Waits `duration`, collecting periodic window position samples.
    fn wait_and_sample_window(
        &mut self,
        phase: &str,
        duration: Duration,
        stop: &StopToken,
    ) -> Vec<WindowSample>;

    /// Reads Live Captions' "Include microphone audio" toggle.
    fn include_microphone(&mut self) -> Result<bool, String>;

    /// Sets Live Captions' "Include microphone audio" toggle, collecting any window samples
    /// observed during the operation.
    fn set_include_microphone(
        &mut self,
        phase: &str,
        on: bool,
    ) -> Result<Vec<WindowSample>, String>;

    /// Closes the Live Captions instance launched by this probe (never touches external instances).
    fn close_launched(&mut self) -> Result<(), String>;
}

/// Structured JSONL event written by `lc-lang`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProbeRecord {
    /// Run metadata emitted first.
    Meta {
        /// `"dry"` or `"live"`.
        mode: String,
        /// Target locales exercised (`["en-US", "ko-KR"]`).
        targets: Vec<String>,
        /// Original `CaptionLanguage` value observed before any write.
        original_registry: Option<String>,
        /// Number of Check 3 timing rounds.
        rounds: usize,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Check 1: cold start after writing `ko-KR`.
    Check1ColdStart {
        /// Target locale (`"ko-KR"`).
        target: String,
        /// Startup guidance banner observed (never spoken caption text).
        guidance: Option<String>,
        /// Whether guidance indicated Korean.
        matched: bool,
        /// Elapsed milliseconds from launch to guidance banner.
        elapsed_ms: u64,
        /// Check 1 pass flag.
        passed: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Check 2: editing registry while Live Captions is already running.
    Check2LiveEdit {
        /// Tag written while running (`"en-US"`).
        written: String,
        /// Wait duration in milliseconds.
        wait_ms: u64,
        /// Guidance observed after waiting without restart.
        guidance_after_wait: Option<String>,
        /// Whether guidance switched to `en-US` while running.
        changed_while_running: bool,
        /// Registry value read after closing Live Captions.
        registry_after_close: Option<String>,
        /// Whether `en-US` remained in the registry after closing Live Captions.
        persisted_after_close: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Check 3: one round of close -> write -> launch -> guidance.
    Check3Round {
        /// 1-based round index.
        round: usize,
        /// Target locale for this round.
        target: String,
        /// Guidance banner observed after launch.
        guidance: Option<String>,
        /// Whether guidance matched `target`.
        matched: bool,
        /// Registry value read back after launch.
        registry_confirmed: Option<String>,
        /// Elapsed milliseconds for close -> write -> launch -> guidance.
        elapsed_ms: u64,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Check 4: window position sample recorded during probe execution.
    WindowSample {
        /// Phase name.
        phase: String,
        /// Window left coordinate.
        left: i32,
        /// Window top coordinate.
        top: i32,
        /// Window right coordinate.
        right: i32,
        /// Window bottom coordinate.
        bottom: i32,
        /// `IsWindowVisible`.
        visible: bool,
        /// `IsIconic`.
        iconic: bool,
        /// `true` if visible and intersecting virtual screen.
        onscreen: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Check 5: microphone option preserved/re-enabled across language switch.
    Check5MicReapply {
        /// Mic option state confirmed before switching language.
        before_switch_enabled: bool,
        /// Mic option state observed right after relaunch before re-enabling.
        after_switch_before_reenable: bool,
        /// Mic option state verified after calling `set_include_microphone(true)`.
        after_reenable: bool,
        /// Check 5 pass flag.
        passed: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Registry restoration outcome recorded at the end of the run.
    Restore {
        /// Original `CaptionLanguage` value saved at startup.
        original_registry: Option<String>,
        /// Value read back after restoration.
        restored_registry: Option<String>,
        /// Whether restoration succeeded and matched original.
        restored_ok: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
    /// Final pass/fail summary across all criteria (`lang-plan` 4.6).
    Summary {
        /// Check 1 passed.
        check1_passed: bool,
        /// Check 3 median latency in milliseconds.
        check3_median_ms: u64,
        /// Check 3 passed (`all_matched && median_ms <= 5000`).
        check3_passed: bool,
        /// Number of on-screen window samples recorded (Check 4).
        check4_onscreen_count: usize,
        /// Check 4 passed (`onscreen_count == 0`).
        check4_passed: bool,
        /// Check 5 passed.
        check5_passed: bool,
        /// Overall P-L1 pass verdict.
        overall_passed: bool,
        /// Unix epoch ms.
        ts_ms: u64,
    },
}

/// Summary returned to `main` after running the probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Path where JSONL records were written.
    pub output_path: PathBuf,
    /// Check 1 result.
    pub check1_passed: bool,
    /// Check 2 observation: did live edit take effect without restart?
    pub check2_changed_while_running: bool,
    /// Check 2 observation: did written value survive closing Live Captions?
    pub check2_persisted_after_close: bool,
    /// Check 3 per-round durations in ms.
    pub check3_round_ms: Vec<u64>,
    /// Check 3 median duration in ms.
    pub check3_median_ms: u64,
    /// Check 3 pass flag.
    pub check3_passed: bool,
    /// Check 4 on-screen detection count.
    pub check4_onscreen_count: usize,
    /// Check 4 pass flag.
    pub check4_passed: bool,
    /// Check 5 pass flag.
    pub check5_passed: bool,
    /// Whether the original registry value was restored cleanly.
    pub restored_ok: bool,
    /// Overall P-L1 pass flag.
    pub overall_passed: bool,
}

/// Checks whether a startup guidance banner indicates `locale` (supports English and Korean Windows UI).
#[must_use]
pub fn matches_locale_guidance(guidance: &str, locale: CaptionLocale) -> bool {
    let trimmed = guidance.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    match locale {
        CaptionLocale::KoKr => {
            trimmed.contains("한국어") || lower.contains("korean") || lower.contains("ko-kr")
        }
        CaptionLocale::EnUs => {
            trimmed.contains("영어") || lower.contains("english") || lower.contains("en-us")
        }
        other => lower.contains(&other.tag().to_ascii_lowercase()),
    }
}

/// Sanitizes text before logging: only allows known guidance text (or explicit `ReadyToCaptionTextBlock`
/// text), never spoken captions (`lang-plan` 4.6).
#[must_use]
pub fn sanitize_guidance_for_log(text: Option<String>, from_ready_block: bool) -> Option<String> {
    let raw = text?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if from_ready_block || is_idle_guidance_text(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Computes the median of a non-empty slice of millisecond measurements.
#[must_use]
pub fn median_ms(samples: &[u64]) -> u64 {
    if samples.is_empty() {
        return 0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2
    }
}

/// Encodes an optional registry value into backup file text (`reg_sz:<val>` or `absent`).
#[must_use]
pub fn encode_backup(val: Option<&str>) -> String {
    match val {
        Some(v) => format!("reg_sz:{v}"),
        None => "absent".to_string(),
    }
}

/// Decodes backup file text written by [`encode_backup`].
pub fn decode_backup(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed == "absent" {
        Ok(None)
    } else if let Some(val) = trimmed.strip_prefix("reg_sz:") {
        Ok(Some(val.to_string()))
    } else {
        Err(format!("corrupt backup content: {trimmed:?}"))
    }
}

/// Restores `CaptionLanguage` from a backup file on disk and deletes the backup on success.
pub fn restore_from_backup_file(
    backend: &dyn ProbeBackend,
    backup_path: &Path,
) -> Result<Option<String>, String> {
    let raw = fs::read_to_string(backup_path)
        .map_err(|e| format!("failed to read backup {}: {e}", backup_path.display()))?;
    let original = decode_backup(&raw)?;
    match original.as_deref() {
        Some(val) => backend.write_registry(val)?,
        None => backend.delete_registry()?,
    }
    let _ = fs::remove_file(backup_path);
    backend.read_registry()
}

/// RAII guard ensuring `close_launched()` and original registry restoration run on normal exit,
/// error return, or panic unwind (`lang-plan` 4.6).
struct RestoreGuard<'a, B: ProbeBackend> {
    backend: &'a mut B,
    original: Option<String>,
    backup_path: Option<PathBuf>,
    restored: bool,
}

impl<'a, B: ProbeBackend> RestoreGuard<'a, B> {
    fn new(backend: &'a mut B, original: Option<String>, backup_path: Option<PathBuf>) -> Self {
        Self {
            backend,
            original,
            backup_path,
            restored: false,
        }
    }

    fn restore_now(&mut self) -> Result<Option<String>, String> {
        let _ = self.backend.close_launched();
        match self.original.as_deref() {
            Some(val) => self.backend.write_registry(val)?,
            None => self.backend.delete_registry()?,
        };
        let confirmed = self.backend.read_registry()?;
        let ok = confirmed == self.original;
        if ok {
            self.restored = true;
            if let Some(ref bp) = self.backup_path {
                let _ = fs::remove_file(bp);
            }
        }
        Ok(confirmed)
    }
}

impl<B: ProbeBackend> Drop for RestoreGuard<'_, B> {
    fn drop(&mut self) {
        if !self.restored {
            let _ = self.restore_now();
        }
    }
}

struct JsonlLog {
    writer: BufWriter<File>,
}

impl JsonlLog {
    fn create(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create log directory {}: {e}", parent.display()))?;
        }
        let file = File::create(path)
            .map_err(|e| format!("failed to create JSONL log {}: {e}", path.display()))?;
        Ok(Self {
            writer: BufWriter::new(file),
        })
    }

    fn write(&mut self, record: &ProbeRecord) -> Result<(), String> {
        let line = serde_json::to_string(record)
            .map_err(|e| format!("failed to serialize probe record: {e}"))?;
        writeln!(self.writer, "{line}")
            .map_err(|e| format!("failed to write probe record: {e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("failed to flush probe log: {e}"))
    }
}

fn log_window_samples(
    log: &mut JsonlLog,
    samples: &[WindowSample],
    onscreen_count: &mut usize,
) -> Result<(), String> {
    for s in samples {
        if s.onscreen {
            *onscreen_count += 1;
        }
        log.write(&ProbeRecord::WindowSample {
            phase: s.phase.clone(),
            left: s.left,
            top: s.top,
            right: s.right,
            bottom: s.bottom,
            visible: s.visible,
            iconic: s.iconic,
            onscreen: s.onscreen,
            ts_ms: now_epoch_ms(),
        })?;
    }
    Ok(())
}

/// Runs all 5 P-L1 checks against `backend`, writes JSONL records to `config.output_path`,
/// and guarantees original registry restoration on exit, error, or interruption.
pub fn run_probe<B: ProbeBackend>(
    backend: &mut B,
    config: &ProbeConfig,
    stop: &StopToken,
) -> Result<ProbeOutcome, String> {
    if !config.dry && backend.is_live_captions_running() {
        return Err(
            "LiveCaptions.exe is already running; close it first so P-L1 does not disturb a user session"
                .to_string(),
        );
    }

    let original_registry = backend.read_registry()?;
    if let Some(ref bp) = config.backup_path {
        if !bp.exists() {
            fs::write(bp, encode_backup(original_registry.as_deref()))
                .map_err(|e| format!("failed to write registry backup {}: {e}", bp.display()))?;
        }
    }

    let mut log = JsonlLog::create(&config.output_path)?;
    log.write(&ProbeRecord::Meta {
        mode: if config.dry { "dry" } else { "live" }.to_string(),
        targets: vec![
            CaptionLocale::EnUs.tag().to_string(),
            CaptionLocale::KoKr.tag().to_string(),
        ],
        original_registry: original_registry.clone(),
        rounds: config.rounds,
        ts_ms: now_epoch_ms(),
    })?;

    let mut guard = RestoreGuard::new(
        backend,
        original_registry.clone(),
        config.backup_path.clone(),
    );

    let mut onscreen_count = 0usize;

    // ---- Check 1: Cold start after writing ko-KR to registry
    if stop.is_stopped() {
        return Err("interrupted before Check 1".to_string());
    }
    guard.backend.write_registry(CaptionLocale::KoKr.tag())?;
    let c1_obs =
        guard
            .backend
            .launch_and_wait_guidance("check1_cold_start", config.launch_timeout, stop)?;
    log_window_samples(&mut log, &c1_obs.window_samples, &mut onscreen_count)?;
    if let Some(s) = guard.backend.sample_window_position("check1_after_ready") {
        log_window_samples(&mut log, &[s], &mut onscreen_count)?;
    }
    let check1_matched = c1_obs
        .guidance
        .as_deref()
        .is_some_and(|g| matches_locale_guidance(g, CaptionLocale::KoKr));
    let check1_passed = check1_matched;
    log.write(&ProbeRecord::Check1ColdStart {
        target: CaptionLocale::KoKr.tag().to_string(),
        guidance: c1_obs.guidance.clone(),
        matched: check1_matched,
        elapsed_ms: c1_obs.elapsed_ms,
        passed: check1_passed,
        ts_ms: now_epoch_ms(),
    })?;

    // ---- Check 2: Edit registry to en-US while Live Captions is running (wait 5s), then close & re-read
    if stop.is_stopped() {
        return Err("interrupted before Check 2".to_string());
    }
    guard.backend.write_registry(CaptionLocale::EnUs.tag())?;
    let c2_samples =
        guard
            .backend
            .wait_and_sample_window("check2_live_wait", config.live_edit_wait, stop);
    log_window_samples(&mut log, &c2_samples, &mut onscreen_count)?;
    let c2_guidance = guard.backend.read_guidance()?;
    let c2_changed_while_running = c2_guidance
        .as_deref()
        .is_some_and(|g| matches_locale_guidance(g, CaptionLocale::EnUs));
    guard.backend.close_launched()?;
    let c2_reg_after_close = guard.backend.read_registry()?;
    let c2_persisted_after_close = c2_reg_after_close.as_deref() == Some(CaptionLocale::EnUs.tag());
    log.write(&ProbeRecord::Check2LiveEdit {
        written: CaptionLocale::EnUs.tag().to_string(),
        wait_ms: u64::try_from(config.live_edit_wait.as_millis()).unwrap_or(u64::MAX),
        guidance_after_wait: c2_guidance,
        changed_while_running: c2_changed_while_running,
        registry_after_close: c2_reg_after_close,
        persisted_after_close: c2_persisted_after_close,
        ts_ms: now_epoch_ms(),
    })?;

    // ---- Check 3: Close -> Write -> Launch -> Guidance timing (default 5 rounds)
    let rounds = config.rounds.max(1);
    let mut check3_round_ms = Vec::with_capacity(rounds);
    let mut check3_all_matched = true;
    for idx in 0..rounds {
        if stop.is_stopped() {
            return Err(format!("interrupted before Check 3 round {}", idx + 1));
        }
        let target = if idx % 2 == 0 {
            CaptionLocale::EnUs
        } else {
            CaptionLocale::KoKr
        };
        let phase = format!("check3_round_{}", idx + 1);
        let cycle_start = Instant::now();
        guard.backend.close_launched()?;
        guard.backend.write_registry(target.tag())?;
        let obs = guard
            .backend
            .launch_and_wait_guidance(&phase, config.launch_timeout, stop)?;
        let elapsed_ms = if config.dry {
            obs.elapsed_ms
        } else {
            u64::try_from(cycle_start.elapsed().as_millis()).unwrap_or(u64::MAX)
        };
        log_window_samples(&mut log, &obs.window_samples, &mut onscreen_count)?;
        if let Some(s) = guard
            .backend
            .sample_window_position(&format!("{phase}_after_ready"))
        {
            log_window_samples(&mut log, &[s], &mut onscreen_count)?;
        }
        let reg_confirmed = guard.backend.read_registry()?;
        let matched = obs
            .guidance
            .as_deref()
            .is_some_and(|g| matches_locale_guidance(g, target))
            && reg_confirmed.as_deref() == Some(target.tag());
        if !matched {
            check3_all_matched = false;
        }
        check3_round_ms.push(elapsed_ms);
        log.write(&ProbeRecord::Check3Round {
            round: idx + 1,
            target: target.tag().to_string(),
            guidance: obs.guidance,
            matched,
            registry_confirmed: reg_confirmed,
            elapsed_ms,
            ts_ms: now_epoch_ms(),
        })?;
    }
    let check3_median_ms = median_ms(&check3_round_ms);
    let check3_passed = check3_all_matched && check3_median_ms <= MAX_MEDIAN_RESTART_MS;

    // ---- Check 5: Microphone option enabled -> switch language -> verify reset & re-enable
    if stop.is_stopped() {
        return Err("interrupted before Check 5".to_string());
    }
    // Ensure running in en-US first.
    guard.backend.close_launched()?;
    guard.backend.write_registry(CaptionLocale::EnUs.tag())?;
    let c5_start_obs =
        guard
            .backend
            .launch_and_wait_guidance("check5_setup_en", config.launch_timeout, stop)?;
    log_window_samples(&mut log, &c5_start_obs.window_samples, &mut onscreen_count)?;

    let mic_enable_samples = guard
        .backend
        .set_include_microphone("check5_mic_enable", true)?;
    log_window_samples(&mut log, &mic_enable_samples, &mut onscreen_count)?;
    let before_switch_enabled = guard.backend.include_microphone()?;

    // Switch to ko-KR (close -> write -> launch).
    guard.backend.close_launched()?;
    guard.backend.write_registry(CaptionLocale::KoKr.tag())?;
    let c5_switch_obs =
        guard
            .backend
            .launch_and_wait_guidance("check5_switch_ko", config.launch_timeout, stop)?;
    log_window_samples(&mut log, &c5_switch_obs.window_samples, &mut onscreen_count)?;

    let after_switch_before_reenable = guard.backend.include_microphone()?;
    let mic_reenable_samples = guard
        .backend
        .set_include_microphone("check5_mic_reenable", true)?;
    log_window_samples(&mut log, &mic_reenable_samples, &mut onscreen_count)?;
    let after_reenable = guard.backend.include_microphone()?;

    // Restore mic option back to off before shutting down.
    if let Ok(restore_mic_samples) = guard
        .backend
        .set_include_microphone("check5_mic_cleanup", false)
    {
        log_window_samples(&mut log, &restore_mic_samples, &mut onscreen_count)?;
    }

    let check5_passed = before_switch_enabled && after_reenable;
    log.write(&ProbeRecord::Check5MicReapply {
        before_switch_enabled,
        after_switch_before_reenable,
        after_reenable,
        passed: check5_passed,
        ts_ms: now_epoch_ms(),
    })?;

    // ---- Restore original registry value (guard closes launched Live Captions first)
    let restored_registry = guard.restore_now()?;
    let restored_ok = restored_registry == original_registry;
    log.write(&ProbeRecord::Restore {
        original_registry,
        restored_registry,
        restored_ok,
        ts_ms: now_epoch_ms(),
    })?;

    let check4_passed = onscreen_count == 0;
    let overall_passed =
        check1_passed && check3_passed && check4_passed && check5_passed && restored_ok;
    log.write(&ProbeRecord::Summary {
        check1_passed,
        check3_median_ms,
        check3_passed,
        check4_onscreen_count: onscreen_count,
        check4_passed,
        check5_passed,
        overall_passed,
        ts_ms: now_epoch_ms(),
    })?;

    Ok(ProbeOutcome {
        output_path: config.output_path.clone(),
        check1_passed,
        check2_changed_while_running: c2_changed_while_running,
        check2_persisted_after_close: c2_persisted_after_close,
        check3_round_ms,
        check3_median_ms,
        check3_passed,
        check4_onscreen_count: onscreen_count,
        check4_passed,
        check5_passed,
        restored_ok,
        overall_passed,
    })
}

/// Deterministic in-memory fake [`ProbeBackend`] used by `--dry` and `P-T1` tests.
///
/// Simulates realistic Windows 11 Live Captions behavior:
/// - Reads `CaptionLanguage` only at launch time (live edits do not take effect until restart).
/// - Rewrites its active launch language back to the registry on close (demonstrating why C-L4
///   closes before writing).
/// - Resets "Include microphone audio" to `false` on every fresh launch (demonstrating C-L6).
/// - Keeps its window off-screen/minimized (`onscreen = false`).
#[derive(Debug)]
pub struct DryBackend {
    registry: Arc<Mutex<Option<String>>>,
    running: bool,
    active_locale: Option<String>,
    mic_enabled: bool,
    simulated_latencies_ms: Vec<u64>,
    launch_count: usize,
    /// When `true`, simulates Live Captions rewriting its own launch locale on close.
    pub rewrite_registry_on_close: bool,
}

impl DryBackend {
    /// Creates a new fake backend starting with `initial_registry` (default `"en-US"`).
    #[must_use]
    pub fn new(initial_registry: Option<String>) -> Self {
        Self {
            registry: Arc::new(Mutex::new(initial_registry)),
            running: false,
            active_locale: None,
            mic_enabled: false,
            simulated_latencies_ms: vec![1_650, 1_820, 1_740, 1_910, 1_690],
            launch_count: 0,
            rewrite_registry_on_close: true,
        }
    }

    fn guidance_for(tag: Option<&str>) -> String {
        match tag {
            Some("ko-KR") => "한국어(대한민국)로 캡션 표시 준비 완료".to_string(),
            Some("en-US") => "Ready to caption in English (United States)".to_string(),
            Some(other) => format!("Ready to caption in {other}"),
            None => "Ready to caption in English (United States)".to_string(),
        }
    }

    fn offscreen_sample(phase: &str) -> WindowSample {
        WindowSample {
            phase: phase.to_string(),
            left: -32_000,
            top: -32_000,
            right: -31_400,
            bottom: -31_800,
            visible: true,
            iconic: true,
            onscreen: false,
        }
    }
}

impl ProbeBackend for DryBackend {
    fn read_registry(&self) -> Result<Option<String>, String> {
        Ok(self.registry.lock().unwrap().clone())
    }

    fn write_registry(&self, tag: &str) -> Result<(), String> {
        *self.registry.lock().unwrap() = Some(tag.to_string());
        Ok(())
    }

    fn delete_registry(&self) -> Result<(), String> {
        *self.registry.lock().unwrap() = None;
        Ok(())
    }

    fn is_live_captions_running(&self) -> bool {
        self.running
    }

    fn launch_and_wait_guidance(
        &mut self,
        phase: &str,
        _timeout: Duration,
        stop: &StopToken,
    ) -> Result<LaunchObservation, String> {
        if stop.is_stopped() {
            return Err("stopped".to_string());
        }
        let current = self.read_registry()?;
        self.running = true;
        self.active_locale = current.clone();
        self.mic_enabled = false;
        let latency =
            self.simulated_latencies_ms[self.launch_count % self.simulated_latencies_ms.len()];
        self.launch_count += 1;

        Ok(LaunchObservation {
            guidance: Some(Self::guidance_for(current.as_deref())),
            elapsed_ms: latency,
            window_samples: vec![Self::offscreen_sample(&format!("{phase}_launch"))],
        })
    }

    fn read_guidance(&mut self) -> Result<Option<String>, String> {
        if !self.running {
            return Ok(None);
        }
        Ok(Some(Self::guidance_for(self.active_locale.as_deref())))
    }

    fn sample_window_position(&mut self, phase: &str) -> Option<WindowSample> {
        self.running.then(|| Self::offscreen_sample(phase))
    }

    fn wait_and_sample_window(
        &mut self,
        phase: &str,
        _duration: Duration,
        _stop: &StopToken,
    ) -> Vec<WindowSample> {
        self.sample_window_position(phase).into_iter().collect()
    }

    fn include_microphone(&mut self) -> Result<bool, String> {
        if !self.running {
            return Err("not running".to_string());
        }
        Ok(self.mic_enabled)
    }

    fn set_include_microphone(
        &mut self,
        phase: &str,
        on: bool,
    ) -> Result<Vec<WindowSample>, String> {
        if !self.running {
            return Err("not running".to_string());
        }
        self.mic_enabled = on;
        Ok(vec![Self::offscreen_sample(phase)])
    }

    fn close_launched(&mut self) -> Result<(), String> {
        if self.running {
            if self.rewrite_registry_on_close {
                if let Some(ref active) = self.active_locale {
                    *self.registry.lock().unwrap() = Some(active.clone());
                }
            }
            self.running = false;
            self.active_locale = None;
            self.mic_enabled = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_jsonl(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "rtt-p-l1-test-{tag}-{}-{seq}.jsonl",
            std::process::id()
        ));
        let _ = fs::remove_file(&p);
        p
    }

    #[test]
    fn p_t1_dry_run_completes_all_checks_writes_valid_jsonl_and_restores_registry() {
        let out = temp_jsonl("p-t1");
        let mut cfg = ProbeConfig::defaults(true);
        cfg.output_path = out.clone();
        cfg.rounds = 5;

        let mut backend = DryBackend::new(Some("en-US".to_string()));
        let stop = StopToken::new();
        let outcome = run_probe(&mut backend, &cfg, &stop).expect("dry probe run");

        assert!(outcome.overall_passed);
        assert!(outcome.check1_passed);
        assert!(!outcome.check2_changed_while_running);
        assert!(!outcome.check2_persisted_after_close);
        assert_eq!(outcome.check3_round_ms.len(), 5);
        assert!(outcome.check3_median_ms <= MAX_MEDIAN_RESTART_MS);
        assert!(outcome.check3_passed);
        assert_eq!(outcome.check4_onscreen_count, 0);
        assert!(outcome.check4_passed);
        assert!(outcome.check5_passed);
        assert!(outcome.restored_ok);
        assert_eq!(backend.read_registry().unwrap().as_deref(), Some("en-US"));
        assert!(!backend.is_live_captions_running());

        let raw = fs::read_to_string(&out).expect("read jsonl");
        let records: Vec<ProbeRecord> = raw
            .lines()
            .map(|line| serde_json::from_str::<ProbeRecord>(line).expect("valid jsonl record"))
            .collect();

        assert!(matches!(records.first(), Some(ProbeRecord::Meta { .. })));
        assert!(matches!(
            records.last(),
            Some(ProbeRecord::Summary {
                overall_passed: true,
                check1_passed: true,
                check3_passed: true,
                check4_onscreen_count: 0,
                check4_passed: true,
                check5_passed: true,
                ..
            })
        ));
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, ProbeRecord::Check1ColdStart { .. }))
                .count(),
            1
        );
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, ProbeRecord::Check2LiveEdit { .. }))
                .count(),
            1
        );
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, ProbeRecord::Check3Round { .. }))
                .count(),
            5
        );
        assert!(records.iter().any(|r| matches!(
            r,
            ProbeRecord::WindowSample {
                onscreen: false,
                ..
            }
        )));
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(r, ProbeRecord::Check5MicReapply { .. }))
                .count(),
            1
        );
        assert_eq!(
            records
                .iter()
                .filter(|r| matches!(
                    r,
                    ProbeRecord::Restore {
                        restored_ok: true,
                        ..
                    }
                ))
                .count(),
            1
        );

        let _ = fs::remove_file(&out);
    }

    #[test]
    fn restores_absent_registry_value_even_on_early_interruption() {
        let out = temp_jsonl("interrupt");
        let mut cfg = ProbeConfig::defaults(true);
        cfg.output_path = out.clone();

        let mut backend = DryBackend::new(None);
        let stop = StopToken::new();
        // Write something first then interrupt before Check 1.
        backend.write_registry("ko-KR").unwrap();
        // Reset back to absent as the true initial state, then test backup/restore on error.
        backend.delete_registry().unwrap();
        stop.stop();

        let res = run_probe(&mut backend, &cfg, &stop);
        assert!(res.is_err());
        assert_eq!(backend.read_registry().unwrap(), None);

        let _ = fs::remove_file(&out);
    }

    #[test]
    fn guidance_matcher_and_sanitizer_reject_spoken_captions() {
        assert!(matches_locale_guidance(
            "한국어(대한민국)로 캡션 표시 준비 완료",
            CaptionLocale::KoKr
        ));
        assert!(matches_locale_guidance(
            "Ready to caption in Korean (Korea)",
            CaptionLocale::KoKr
        ));
        assert!(matches_locale_guidance(
            "Ready to caption in English (United States)",
            CaptionLocale::EnUs
        ));
        assert!(!matches_locale_guidance(
            "Ready to caption in English (United States)",
            CaptionLocale::KoKr
        ));

        assert!(
            sanitize_guidance_for_log(Some("Private spoken conversation.".to_string()), false)
                .is_none()
        );
        assert!(sanitize_guidance_for_log(
            Some("Ready to caption in Korean (Korea)".to_string()),
            false
        )
        .is_some());
        assert!(sanitize_guidance_for_log(
            Some("한국어(대한민국)로 캡션 표시 준비 완료".to_string()),
            true
        )
        .is_some());
    }

    #[test]
    fn backup_encode_decode_and_median_helpers() {
        assert_eq!(
            decode_backup(&encode_backup(Some("en-US"))).unwrap(),
            Some("en-US".to_string())
        );
        assert_eq!(decode_backup(&encode_backup(None)).unwrap(), None);
        assert_eq!(median_ms(&[5000, 1200, 2100, 1800, 3000]), 2100);
        assert_eq!(median_ms(&[1000, 2000, 3000, 4000]), 2500);
    }
}

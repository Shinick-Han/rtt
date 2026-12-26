//! Application-level wiring and assembly helpers connecting lower-level crates
//! (`rtt-audio`, `rtt-captions`, `rtt-llm`, `rtt-notes`, `rtt-session`, `rtt-store`)
//! so UI crates depend only on `rtt-runtime` and core contract crates (`refactor-plan` 3.2).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rtt_audio::{RodioPlayer, WasapiActivityMeter, WasapiRecorder};
use rtt_captions::first_run::{live_captions_availability, ConsentHelper};
use rtt_captions::LiveCaptionsSource;
use rtt_core::{CaptionLocale, CaptionSource, Clock, Config, Lang, SharedNotesSettings};
use rtt_session_core::{
    ActivityMeter, CaptionLocaleSwitch, EngineGate, MicCaptionsSwitch, MicMode, Player, Recorder,
    SessionBackend, SessionCommand, SessionUpdate, SpeakerParams, WorkMode,
};
use rtt_store::local_utc_offset;

use crate::assembly::PreparedAssembly;
use crate::gate::SharedEngineGate;
use crate::process_tree::Win32ProcessSpawner;

pub use rtt_audio::SUPPORTED_EXTENSIONS;
pub use rtt_captions::first_run::{ConsentProgress, LiveCaptionsAvailability};
pub use rtt_captions::installed_caption_locales;
pub use rtt_llm::{KeySource, KeyStore, SessionSelector};

/// Resolve a one-shot startup override without changing saved settings.
pub fn resolve_cli_reply_target(
    agent: rtt_core::CliAgentKind,
    selector: SessionSelector,
    cwd_hint: Option<&Path>,
    tool_mode: rtt_core::CliToolMode,
    cancel: &rtt_core::CancelToken,
) -> Result<rtt_core::ReplyBackend, rtt_core::LlmError> {
    rtt_llm::cli_sessions::resolve_cli_session(
        agent,
        selector,
        cwd_hint,
        tool_mode,
        &Win32ProcessSpawner::new(),
        cancel,
    )
}

pub use rtt_session::{
    load_tui_config, parse_tui_config_str, save_tui_config, update_tui_layout_config,
    SessionController, SessionControllerConfig, SettingsController, TuiConfig, TuiConfigLoadResult,
    TuiLayoutConfig,
};

/// CLI startup overrides passed to [`prepare_session_with_overrides`] (U-10, MU-6, U-L5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionOverrides {
    /// Optional operating mode override (`--mode`).
    pub mode: Option<WorkMode>,
    /// Optional microphone mode override (`--mic`).
    pub mic: Option<MicMode>,
    /// Optional one-shot translation target language override (`--to`), never persisted to `tui.json`.
    pub to: Option<Lang>,
    /// Optional initial Live Captions recognition locale (`--from`), dispatched as `SetCaptionLocale`.
    pub from: Option<CaptionLocale>,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
}

/// Assembled pre-loop session components produced by [`prepare_session`].
///
/// Separating controller + gate creation from [`crate::assembly::AssembledRuntime::start_gated`]
/// ensures that `play <file>` updates [`SharedEngineGate`] **before** the gated caption supervisor
/// starts (so pre-transcribed files never transiently spawn Live Captions, C-1 / U-10).
pub struct PreparedSession {
    /// Single-threaded session controller implementing [`SessionBackend`].
    pub controller: SessionController,
    /// Shared runtime engine gate synced to initial mode and startup `play <file>` state.
    pub gate: Arc<SharedEngineGate>,
    /// Display string of the resolved `sessions_dir` for the Sessions screen (U-7).
    pub sessions_dir_display: String,
    /// Persisted `last_open_dir` from `tui.json` for the file explorer (U-9).
    pub last_open_dir: Option<PathBuf>,
    /// Any `tui.json` load notices to forward into `AssemblyConfig::startup_notices`.
    pub config_notices: Vec<String>,
    /// Session updates emitted by startup `play <file>` (applied after `snapshot()`).
    pub initial_session_updates: Vec<SessionUpdate>,
    /// Whether mouse input is enabled (`tui.json` `mouse`, M-10).
    pub mouse_enabled: bool,
    /// Whether the Live notes pane is initially shown (`tui.json` `notes_pane`, L-6).
    pub notes_pane: bool,
}

/// Factory building an [`ActivityMeter`] from loaded [`SpeakerParams`] and a shared [`Clock`].
pub type ActivityMeterFactory =
    Box<dyn FnOnce(SpeakerParams, Arc<dyn Clock>) -> Arc<dyn ActivityMeter>>;

/// Injectable hardware/backend dependencies for [`prepare_session_with_deps`] (MU-7).
pub struct SessionDeps {
    /// Primary audio recorder (system output loopback by default).
    pub recorder: Box<dyn Recorder>,
    /// Optional secondary microphone recorder for dual-track recording (MS-3, MU-7).
    pub mic_recorder: Option<Box<dyn Recorder>>,
    /// Audio player for recorded sessions and external files.
    pub player: Box<dyn Player>,
    /// Optional factory creating the [`ActivityMeter`] from `tui.json`'s [`SpeakerParams`]
    /// and the shared [`Clock`] (MU-7, RT-1).
    pub make_meter: Option<ActivityMeterFactory>,
    /// Shared clock used across session controller, activity meter, caption source, and engine.
    pub clock: Arc<dyn Clock>,
}

/// Constructs production [`SessionDeps`] backed by WASAPI loopback/microphone recorders,
/// [`RodioPlayer`], and [`WasapiActivityMeter`].
#[must_use]
pub fn system_session_deps(clock: Arc<dyn Clock>) -> SessionDeps {
    SessionDeps {
        recorder: Box::new(WasapiRecorder::new()),
        mic_recorder: Some(Box::new(WasapiRecorder::new())),
        player: Box::new(RodioPlayer::new()),
        make_meter: Some(Box::new(|params, meter_clock| {
            Arc::new(WasapiActivityMeter::new(params, meter_clock))
        })),
        clock,
    }
}

/// Loads `tui.json`, resolves the initial [`WorkMode`] (`mode_override` or `default_mode`),
/// builds the [`SharedEngineGate`] and [`SessionController`], and executes startup `OpenFile`
/// when `play_file` is supplied (U-10, C-1).
#[must_use]
pub fn prepare_session(
    data_dir: &Path,
    mode_override: Option<WorkMode>,
    play_file: Option<PathBuf>,
    recorder: Box<dyn Recorder>,
    player: Box<dyn Player>,
    clock: Arc<dyn Clock>,
) -> PreparedSession {
    prepare_session_with_deps(
        data_dir,
        mode_override,
        None,
        play_file,
        SessionDeps {
            recorder,
            mic_recorder: None,
            player,
            make_meter: None,
            clock,
        },
    )
}

/// Loads `tui.json`, resolves initial [`WorkMode`] and [`MicMode`] (`mode_override` /
/// `mic_override` falling back to `default_mode` / `default_mic`), builds [`SharedEngineGate`]
/// (with optional [`ActivityMeter`] + [`SpeakerParams`]) and [`SessionController`] (with optional
/// microphone [`Recorder`]), and executes startup `OpenFile` when `play_file` is supplied
/// (U-10, C-1, MU-7).
#[must_use]
pub fn prepare_session_with_deps(
    data_dir: &Path,
    mode_override: Option<WorkMode>,
    mic_override: Option<MicMode>,
    play_file: Option<PathBuf>,
    deps: SessionDeps,
) -> PreparedSession {
    prepare_session_with_overrides(
        data_dir,
        SessionOverrides {
            mode: mode_override,
            mic: mic_override,
            to: None,
            from: None,
            play_file,
        },
        deps,
    )
}

/// Loads `tui.json`, applies one-shot CLI overrides (`--mode`, `--mic`, `--to`, `--from`,
/// `play <file>`), builds [`SharedEngineGate`] and [`SessionController`], and dispatches startup
/// `SetCaptionLocale` (`--from`) and `OpenFile` (`play <file>`) without mutating `tui.json`
/// for `--to` (U-10, C-1, MU-7, U-L5, U-L6).
#[must_use]
pub fn prepare_session_with_overrides(
    data_dir: &Path,
    overrides: SessionOverrides,
    deps: SessionDeps,
) -> PreparedSession {
    let loaded_tui = load_tui_config(data_dir);
    let initial_mode = overrides.mode.unwrap_or(loaded_tui.config.default_mode);
    let initial_mic = overrides.mic.unwrap_or(loaded_tui.config.default_mic);
    let initial_target = overrides.to.unwrap_or(loaded_tui.config.target_language);
    let speaker_params = loaded_tui.config.speaker;
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local_offset = local_utc_offset();

    let mut ctrl_cfg = SessionControllerConfig::from_tui_config(
        &loaded_tui.config,
        user_profile.as_deref(),
        data_dir.to_path_buf(),
        local_offset,
    );
    ctrl_cfg.initial_mode = initial_mode;
    ctrl_cfg.initial_mic = initial_mic;
    ctrl_cfg.target_language = initial_target;
    ctrl_cfg.translate_me = speaker_params.translate_me;
    ctrl_cfg.installed_caption_locales = installed_caption_locales();
    let sessions_dir_display = ctrl_cfg.sessions_dir.to_string_lossy().into_owned();

    let mut gate = SharedEngineGate::from_mode(initial_mode);
    if let Some(make_meter) = deps.make_meter {
        let meter = make_meter(speaker_params, Arc::clone(&deps.clock));
        gate = gate.with_speaker(meter, speaker_params);
    }
    let gate = Arc::new(gate);
    gate.set_target_language(initial_target);

    let mut controller = SessionController::new(
        ctrl_cfg,
        deps.recorder,
        deps.player,
        Arc::clone(&gate) as Arc<dyn EngineGate>,
        deps.clock,
    );
    if let Some(mic_recorder) = deps.mic_recorder {
        controller = controller.with_mic_recorder(mic_recorder);
    }

    let mut initial_session_updates = Vec::new();
    if let Some(locale) = overrides.from {
        initial_session_updates.extend(controller.handle(SessionCommand::SetCaptionLocale(locale)));
    }
    if let Some(path) = overrides.play_file {
        initial_session_updates.extend(controller.handle(SessionCommand::OpenFile(path)));
    }

    PreparedSession {
        controller,
        gate,
        sessions_dir_display,
        last_open_dir: loaded_tui.config.last_open_dir,
        config_notices: loaded_tui.notices,
        initial_session_updates,
        mouse_enabled: loaded_tui.config.mouse,
        notes_pane: loaded_tui.config.notes_pane,
    }
}

/// Builds a production [`LiveCaptionsSource`] wired to the shared clock, microphone captions
/// switch, and recognition locale switch.
#[must_use]
pub fn live_captions_source(
    config: &Config,
    clock: Arc<dyn Clock>,
    mic_switch: Arc<MicCaptionsSwitch>,
    locale_switch: Arc<CaptionLocaleSwitch>,
) -> Box<dyn CaptionSource> {
    Box::new(
        LiveCaptionsSource::from_config(config)
            .with_clock(clock)
            .with_mic_switch(mic_switch)
            .with_locale_switch(locale_switch),
    )
}

/// Executes the `--merge-reviews` CLI flow against `data_dir`, writing status lines to `out`.
///
/// Returns `Ok(true)` when zero reviews failed to sync, or `Ok(false)` when at least one failed.
pub fn run_merge_reviews_cli<W: io::Write>(data_dir: &Path, out: &mut W) -> io::Result<bool> {
    let loaded = rtt_store::load_config(data_dir);
    let store = rtt_notes::ReviewStore::new(data_dir.to_path_buf());
    let settings = SharedNotesSettings::new(loaded.config.notes_settings());
    let queue = rtt_notes::ReviewQueue::new(store, settings);
    rtt_notes::run_merge_reviews(&queue, out)
}

/// Abstraction over [`ConsentHelper`] so first-run consent transitions can be tested deterministically.
pub trait ConsentSession: Send {
    /// Polls the current Live Captions consent / speech-pack download progress.
    fn poll(&mut self) -> ConsentProgress;

    /// Closes Live Captions only if this helper launched it.
    fn finish(self: Box<Self>);
}

struct RealConsentSession(ConsentHelper);

impl ConsentSession for RealConsentSession {
    fn poll(&mut self) -> ConsentProgress {
        self.0.poll()
    }

    fn finish(self: Box<Self>) {
        self.0.finish();
    }
}

/// Injectable first-run Live Captions probe and consent starter (`W6-onboard.md`).
pub trait FirstRunCaptions: Send {
    /// Checks whether Windows Live Captions is ready, needs first-run consent, or is missing.
    fn availability(&mut self) -> LiveCaptionsAvailability;

    /// Launches (or attaches to) a visible Live Captions window for user consent.
    fn start_consent(&mut self) -> Result<Box<dyn ConsentSession>, String>;
}

/// Production [`FirstRunCaptions`] backed by `rtt_captions::first_run`.
#[derive(Debug, Default)]
pub struct SystemFirstRunCaptions;

impl FirstRunCaptions for SystemFirstRunCaptions {
    fn availability(&mut self) -> LiveCaptionsAvailability {
        live_captions_availability()
    }

    fn start_consent(&mut self) -> Result<Box<dyn ConsentSession>, String> {
        ConsentHelper::start().map(|h| Box::new(RealConsentSession(h)) as Box<dyn ConsentSession>)
    }
}

/// Constructs a [`SettingsController`] wired to `prepared`'s shared LLM switch,
/// price table, and notes settings, and starts its background price backfill (`onboard-plan` 3.4).
#[must_use]
pub fn new_settings_controller(
    data_dir: &Path,
    prepared: &PreparedAssembly,
    key_store: Arc<dyn KeyStore>,
    key_source: KeySource,
) -> SettingsController {
    let mut controller = SettingsController::new(
        data_dir.to_path_buf(),
        prepared.assembly.config.clone(),
        key_store,
        key_source,
        Arc::clone(&prepared.llm_switch),
        prepared.initial_key.clone(),
    )
    .with_shared_prices(prepared.shared_prices.clone())
    .with_reply_backend(prepared.reply_backend.clone())
    .with_cli_session_lister(Arc::new(rtt_llm::SystemCliSessionLister::new(Arc::new(
        Win32ProcessSpawner::new(),
    ))))
    .with_notes_settings(prepared.notes_settings.clone());
    controller.start_price_backfill();
    controller
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use rtt_core::{Lang, Timestamp};
    use rtt_llm::MemoryKeyStore;
    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{MicMode, SettingsBackend, WorkMode};
    use rtt_testkit::ManualClock;

    use crate::assembly::prepare_assembly;

    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rtt_runtime_app_{tag}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn prepare_session_applies_mode_override_to_gate_and_defaults() {
        let dir = unique_temp_dir("prepare_mode");
        let sessions_dir = dir.join("sessions");
        let tui_json = format!(
            r#"{{"sessions_dir": "{}"}}"#,
            sessions_dir.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(dir.join("tui.json"), tui_json).expect("write tui.json");

        let clock = Arc::new(ManualClock::new(Timestamp::from_millis(1_795_521_600_000)));
        let prepared = prepare_session(
            &dir,
            Some(WorkMode::RecordOnly),
            None,
            Box::new(FakeRecorder::new()),
            Box::new(FakePlayer::new()),
            clock,
        );

        assert!(!prepared.gate.captions());
        assert!(!prepared.gate.translation());
        assert_eq!(
            prepared.sessions_dir_display,
            sessions_dir.to_string_lossy()
        );
        assert!(prepared.config_notices.is_empty());
        assert!(prepared.initial_session_updates.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_session_with_overrides_applies_one_shot_to_without_mutating_tui_json() {
        let dir = unique_temp_dir("prepare_overrides");
        let sessions_dir = dir.join("sessions");
        let tui_json = format!(
            r#"{{"sessions_dir": "{}", "default_mode": "translate", "default_mic": "off", "target_language": "ko"}}"#,
            sessions_dir.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(dir.join("tui.json"), &tui_json).expect("write tui.json");

        let clock = Arc::new(ManualClock::new(Timestamp::from_millis(1_795_521_600_000)));
        let prepared = prepare_session_with_overrides(
            &dir,
            SessionOverrides {
                mode: Some(WorkMode::Transcribe),
                mic: Some(MicMode::Record),
                to: Some(Lang::Ja),
                from: None,
                play_file: None,
            },
            SessionDeps {
                recorder: Box::new(FakeRecorder::new()),
                mic_recorder: Some(Box::new(FakeRecorder::new())),
                player: Box::new(FakePlayer::new()),
                make_meter: None,
                clock,
            },
        );

        assert!(prepared.gate.captions());
        assert!(!prepared.gate.translation());
        assert_eq!(prepared.gate.target_language(), Lang::Ja);

        let persisted = load_tui_config(&dir);
        assert_eq!(persisted.config.target_language, Lang::Ko);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_merge_reviews_cli_empty_dir_reports_zero_pending_and_succeeds() {
        let dir = unique_temp_dir("merge_reviews_empty");
        let mut out = Vec::new();
        let ok = run_merge_reviews_cli(&dir, &mut out).expect("merge reviews");
        assert!(ok);
        assert_eq!(String::from_utf8_lossy(&out), "pending 0\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_shot_coach_is_shared_by_settings_and_router_without_an_api_key() {
        let dir = unique_temp_dir("reply_coach");
        let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
        let prepared = prepare_assembly(&dir, store.as_ref(), KeySource::Missing);
        let target = rtt_core::ReplyBackend::CliSession {
            agent: rtt_core::CliAgentKind::Claude,
            session_id: "one-shot".into(),
            session_path: None,
            cwd: None,
            label: "test".into(),
            tool_mode: rtt_core::CliToolMode::NoTools,
        };
        prepared.reply_backend.set(target.clone());
        let mut controller = new_settings_controller(&dir, &prepared, store, KeySource::Missing);
        let router = &prepared.assembly.llm_available;
        assert!(!router.available());
        assert_eq!(router.active_reply_backend(), target);
        assert_eq!(controller.status().reply_backend, target);
        assert!(!dir.join("config.json").exists());
        controller.send(rtt_session_core::SettingsCommand::SetReplyBackend(
            rtt_core::ReplyBackend::Api,
        ));
        assert_eq!(router.active_reply_backend(), rtt_core::ReplyBackend::Api);
        drop(controller);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_settings_controller_wires_prepared_assembly_without_key() {
        let dir = unique_temp_dir("settings_ctrl");
        let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
        let prepared = prepare_assembly(&dir, store.as_ref(), KeySource::Missing);
        let controller = new_settings_controller(&dir, &prepared, store, KeySource::Missing);

        let status = controller.status();
        assert!(status.key.is_none());
        assert_eq!(status.provider, prepared.assembly.config.provider);
        assert_eq!(
            status.translate_model,
            prepared.assembly.config.translate_model
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lf_t6_prepare_session_initializes_translate_me_from_tui_json() {
        let dir = unique_temp_dir("prepare_translate_me");
        let sessions_dir = dir.join("sessions");
        let tui_json = format!(
            r#"{{"sessions_dir": "{}", "speaker": {{"translate_me": true, "lag_max_ms": 2000}}}}"#,
            sessions_dir.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(dir.join("tui.json"), tui_json).expect("write tui.json");

        let clock = Arc::new(ManualClock::new(Timestamp::from_millis(1_795_521_600_000)));
        let prepared = prepare_session_with_overrides(
            &dir,
            SessionOverrides::default(),
            SessionDeps {
                recorder: Box::new(FakeRecorder::new()),
                mic_recorder: None,
                player: Box::new(FakePlayer::new()),
                make_meter: None,
                clock,
            },
        );

        assert!(prepared.gate.translate_me());
        assert!(prepared
            .controller
            .snapshot()
            .contains(&SessionUpdate::TranslateMe(true)));

        let _ = fs::remove_dir_all(&dir);
    }
}

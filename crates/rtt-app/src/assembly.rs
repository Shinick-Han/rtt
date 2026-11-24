//! Full application assembly connecting `rtt-store`, `rtt-llm`, `rtt-pipeline`, `rtt-ui`,
//! and an injectable [`rtt_core::CaptionSource`] (T0.7–T0.10).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, ReplySuggester, SourceStatus,
    StopToken, SystemClock, Timestamp, Translator, UiCommand, UiCommandSink, UiSink,
};
use rtt_llm::{KeySource, OpenAiClient};
use rtt_pipeline::{spawn_pipeline, PipelineDeps, PipelineHandle};
use rtt_store::{load_config, DataStore, UtcOffset};
use rtt_ui::{create_ui, UiError, UiOptions};

use crate::panic_guard::{spawn_guarded, GuardedThread, ThreadExit};

const IDLE_POLL_SLICE: Duration = Duration::from_millis(50);

/// Placeholder [`CaptionSource`] used until `rtt-captions` (W1) is merged.
///
/// Emits `SourceStatus::Unavailable` once and waits cooperatively on [`StopToken`].
#[derive(Debug, Clone)]
pub struct PendingCaptionSource {
    reason: String,
}

impl PendingCaptionSource {
    /// Creates a placeholder source reporting `reason`.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Default for PendingCaptionSource {
    fn default() -> Self {
        Self::new("자막 소스(rtt-captions) 통합 대기 중")
    }
}

impl CaptionSource for PendingCaptionSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        sink(CaptionEvent::Status(SourceStatus::Unavailable {
            reason: self.reason,
        }));
        while !stop.is_stopped() {
            thread::sleep(IDLE_POLL_SLICE);
        }
    }
}

/// Dependencies needed to run the real `rtt-store` + `rtt-pipeline` + `CaptionSource` runtime.
pub struct AssemblyConfig {
    /// Data directory for `config.json`, `usage.json`, `history/`, `window.json`, and `rtt.log`.
    pub data_dir: PathBuf,
    /// Loaded application configuration.
    pub config: Config,
    /// Startup notices (e.g. invalid `config.json` fields) delivered once on pipeline start.
    pub startup_notices: Vec<String>,
    /// Translation service (`OpenAiClient` in production or fake in tests).
    pub translator: Arc<dyn Translator>,
    /// Reply suggestion service (`OpenAiClient` in production or fake in tests).
    pub reply_suggester: Arc<dyn ReplySuggester>,
    /// Whether an API key is configured (`false` disables LLM calls and emits a notice).
    pub has_api_key: bool,
    /// Clock injected into `rtt-pipeline`.
    pub clock: Arc<dyn Clock>,
    /// Local UTC offset used for daily usage/history partitioning.
    pub utc_offset: UtcOffset,
    /// Optional explicit session identifier; generated automatically when `None`.
    pub session_id: Option<String>,
}

/// Shutdown report for [`AssembledRuntime`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledShutdownReport {
    /// Exit status of the supervised captions worker thread.
    pub captions: ThreadExit,
}

/// Running real-pipeline + supervised-captions assembly handle.
///
/// Startup order:
/// 1. `rtt-pipeline` starts first (`spawn_pipeline`), loading `usage.json` and recent `history/`.
/// 2. Supervised `captions` thread starts second and feeds events into the pipeline's `CaptionSink`.
///
/// Shutdown order:
/// 1. `StopToken::stop()` is triggered.
/// 2. `captions` thread is joined first so no new events arrive.
/// 3. `PipelineHandle::join()` flushes `usage.json` and joins all LLM worker threads.
pub struct AssembledRuntime {
    stop: StopToken,
    captions_thread: GuardedThread,
    pipeline: PipelineHandle,
}

impl AssembledRuntime {
    /// Starts the real `rtt-pipeline` and supervised `CaptionSource` wired to `ui_sink`.
    pub fn start(
        cfg: AssemblyConfig,
        caption_source: Box<dyn CaptionSource>,
        ui_sink: Arc<dyn UiSink>,
    ) -> io::Result<(Self, UiCommandSink)> {
        let stop = StopToken::new();
        let session_id = cfg.session_id.unwrap_or_else(generate_session_id);
        let store = DataStore::with_offset(&cfg.data_dir, session_id, cfg.utc_offset);

        let mut deps = PipelineDeps::production(
            cfg.config,
            store,
            cfg.translator,
            cfg.reply_suggester,
            Arc::clone(&ui_sink),
            stop.clone(),
        )
        .with_api_key_state(cfg.has_api_key)
        .with_startup_notices(cfg.startup_notices)
        .with_utc_offset(cfg.utc_offset);
        deps.clock = cfg.clock;

        let pipeline = spawn_pipeline(deps)?;
        let caption_sink = pipeline.caption_sink();
        let pipeline_cmd_sink = pipeline.ui_command_sink();

        let captions_stop = stop.clone();
        let captions_thread = match spawn_guarded("captions", Arc::clone(&ui_sink), move || {
            caption_source.run(caption_sink, captions_stop);
        }) {
            Ok(handle) => handle,
            Err(err) => {
                stop.stop();
                pipeline.join();
                return Err(err);
            }
        };

        let cmd_stop = stop.clone();
        let command_sink: UiCommandSink = Box::new(move |cmd: UiCommand| {
            if cmd == UiCommand::Quit {
                cmd_stop.stop();
            }
            pipeline_cmd_sink(cmd);
        });

        Ok((
            Self {
                stop,
                captions_thread,
                pipeline,
            },
            command_sink,
        ))
    }

    /// Returns a clone of the shared cooperative [`StopToken`].
    #[must_use]
    pub fn stop_token(&self) -> StopToken {
        self.stop.clone()
    }

    /// Triggers shutdown without blocking.
    pub fn request_stop(&self) {
        self.stop.stop();
        self.pipeline.stop();
    }

    /// Shuts down and joins threads in order: captions first, then pipeline (flushing storage).
    #[must_use]
    pub fn shutdown(self) -> AssembledShutdownReport {
        log::info!(target: "rtt_app::assembly", "shutting down assembled runtime");
        self.stop.stop();
        let captions = self.captions_thread.join();
        self.pipeline.join();
        log::info!(
            target: "rtt_app::assembly",
            "assembled runtime stopped (captions={:?})",
            captions
        );
        AssembledShutdownReport { captions }
    }
}

/// Errors that can occur when running the full desktop application.
#[derive(Debug)]
pub enum AppError {
    /// Failed to spawn background threads.
    Io(io::Error),
    /// Slint desktop UI initialization or event loop error.
    Ui(UiError),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "runtime I/O error: {err}"),
            Self::Ui(err) => write!(f, "UI error: {err}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<UiError> for AppError {
    fn from(err: UiError) -> Self {
        Self::Ui(err)
    }
}

/// Runs the complete RTT desktop application on the main thread:
/// loads `config.json`, creates `rtt-ui`, wires `OpenAiClient`, starts `rtt-pipeline` and
/// `caption_source`, runs the Slint event loop, and performs ordered shutdown on exit.
pub fn run_desktop_app(
    data_dir: &Path,
    key_source: KeySource,
    caption_source: Box<dyn CaptionSource>,
) -> Result<(), AppError> {
    let loaded = load_config(data_dir);
    let client = Arc::new(OpenAiClient::new(&loaded.config, key_source));
    let has_api_key = client.has_key();

    if !has_api_key {
        log::warn!(
            target: "rtt_app::assembly",
            "OPENAI_API_KEY is not configured; running in caption-only mode"
        );
    }

    let ui_options = UiOptions::from_config(&loaded.config, Some(data_dir));
    let cmd_slot: Arc<Mutex<Option<UiCommandSink>>> = Arc::new(Mutex::new(None));
    let cmd_forwarder = Arc::clone(&cmd_slot);
    let on_command: UiCommandSink = Box::new(move |cmd: UiCommand| {
        if let Ok(guard) = cmd_forwarder.lock() {
            if let Some(ref sink) = *guard {
                sink(cmd);
            }
        }
    });

    let (ui_sink, ui_app) = create_ui(ui_options, on_command);
    let shared_ui_sink: Arc<dyn UiSink> = Arc::new(ui_sink);

    let assembly_cfg = AssemblyConfig {
        data_dir: data_dir.to_path_buf(),
        config: loaded.config,
        startup_notices: loaded.notices,
        translator: Arc::clone(&client) as Arc<dyn Translator>,
        reply_suggester: client as Arc<dyn ReplySuggester>,
        has_api_key,
        clock: Arc::new(SystemClock),
        utc_offset: PipelineDeps::default_utc_offset(),
        session_id: None,
    };

    let (runtime, command_sink) =
        AssembledRuntime::start(assembly_cfg, caption_source, shared_ui_sink)?;
    if let Ok(mut guard) = cmd_slot.lock() {
        *guard = Some(command_sink);
    }

    let ui_result = ui_app.run();

    // Release command sink and join workers cleanly regardless of UI exit status.
    if let Ok(mut guard) = cmd_slot.lock() {
        guard.take();
    }
    let _report = runtime.shutdown();

    ui_result?;
    Ok(())
}

fn generate_session_id() -> String {
    format!(
        "rtt-{}-{}",
        std::process::id(),
        Timestamp::now_utc().as_millis()
    )
}

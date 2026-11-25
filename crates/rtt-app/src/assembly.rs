//! Desktop application assembly connecting [`rtt_runtime`] and `rtt-ui` (T0.7–T0.10).

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rtt_core::{CaptionSource, Config, UiCommand, UiCommandSink, UiSink};
use rtt_llm::KeySource;
use rtt_ui::{create_ui, UiError, UiOptions};

pub use rtt_runtime::assembly::{
    prepare_assembly, AssembledRuntime, AssembledShutdownReport, AssemblyConfig,
};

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
/// the caption source built from the loaded [`Config`], runs the Slint event loop, and
/// performs ordered shutdown on exit.
pub fn run_desktop_app(
    data_dir: &Path,
    key_source: KeySource,
    make_caption_source: impl FnOnce(&Config) -> Box<dyn CaptionSource>,
) -> Result<(), AppError> {
    let assembly_cfg = prepare_assembly(data_dir, key_source);
    let caption_source = make_caption_source(&assembly_cfg.config);
    let ui_options = UiOptions::from_config(&assembly_cfg.config, Some(data_dir));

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

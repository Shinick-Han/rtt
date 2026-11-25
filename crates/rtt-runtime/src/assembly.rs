//! Headless engine assembly connecting `rtt-store`, `rtt-llm`, `rtt-pipeline`,
//! and a [`CaptionSource`] (T0.7–T0.10).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, ReplySuggester, StopToken,
    SystemClock, Timestamp, Translator, UiCommand, UiCommandSink, UiSink,
};
use rtt_llm::{KeySource, OpenAiClient};
use rtt_pipeline::{spawn_pipeline, PipelineDeps, PipelineHandle};
use rtt_store::{load_config, DataStore, UtcOffset};

use crate::panic_guard::{spawn_guarded, GuardedThread, ThreadExit};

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

/// Loads `config.json` from `data_dir`, builds [`OpenAiClient`] from `key_source`,
/// determines API key availability, and constructs an [`AssemblyConfig`] shared by
/// both desktop (`rtt-app`) and terminal (`rtt-tui`) frontends.
#[must_use]
pub fn prepare_assembly(data_dir: &Path, key_source: KeySource) -> AssemblyConfig {
    let loaded = load_config(data_dir);
    let client = Arc::new(OpenAiClient::new(&loaded.config, key_source));
    let has_api_key = client.has_key();

    if !has_api_key {
        log::warn!(
            target: "rtt_app::assembly",
            "OPENAI_API_KEY is not configured; running in caption-only mode"
        );
    }

    AssemblyConfig {
        data_dir: data_dir.to_path_buf(),
        config: loaded.config,
        startup_notices: loaded.notices,
        translator: Arc::clone(&client) as Arc<dyn Translator>,
        reply_suggester: client as Arc<dyn ReplySuggester>,
        has_api_key,
        clock: Arc::new(SystemClock),
        utc_offset: PipelineDeps::default_utc_offset(),
        session_id: None,
    }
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
/// 2. `captions` thread is joined first so no new events arrive and owned Live Captions closes.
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
        let pipeline_caption_sink = pipeline.caption_sink();
        let pipeline_cmd_sink = pipeline.ui_command_sink();

        // Log SourceStatus transitions at info level without ever logging caption text (C-SEC-4).
        let logging_caption_sink: CaptionSink = Box::new(move |event: CaptionEvent| {
            if let CaptionEvent::Status(ref status) = event {
                log::info!(target: "rtt_app::captions", "SourceStatus::{status:?}");
            }
            pipeline_caption_sink(event);
        });

        let captions_stop = stop.clone();
        let captions_thread = match spawn_guarded("captions", Arc::clone(&ui_sink), move || {
            caption_source.run(logging_caption_sink, captions_stop);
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

fn generate_session_id() -> String {
    format!(
        "rtt-{}-{}",
        std::process::id(),
        Timestamp::now_utc().as_millis()
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rtt_llm::ApiKey;

    use super::*;

    #[test]
    fn prepare_assembly_loads_config_and_reports_key_presence() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rtt_runtime_prepare_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        fs::write(
            dir.join("config.json"),
            r#"{"hotkey": "ctrl+shift+k", "context_pairs": "bad"}"#,
        )
        .expect("write config");

        let without_key = prepare_assembly(&dir, KeySource::Missing);
        assert_eq!(without_key.data_dir, dir);
        assert_eq!(without_key.config.hotkey, "ctrl+shift+k");
        assert!(!without_key.has_api_key);
        assert!(!without_key.startup_notices.is_empty());

        let key = ApiKey::new("sk-test-placeholder").expect("valid test key");
        let with_key = prepare_assembly(&dir, KeySource::Static(key));
        assert!(with_key.has_api_key);

        let _ = fs::remove_dir_all(&dir);
    }
}

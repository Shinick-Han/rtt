//! Headless engine assembly connecting `rtt-store`, `rtt-llm`, `rtt-pipeline`,
//! and a [`CaptionSource`] (T0.7–T0.10).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, Phase, ReplySuggester, SentenceId,
    SentenceUpdate, StopToken, SystemClock, Timestamp, Translator, UiCommand, UiCommandSink,
    UiSink,
};
use rtt_llm::{KeySource, OpenAiClient};
use rtt_pipeline::{spawn_pipeline, spawn_pipeline_with_speaker, PipelineDeps, PipelineHandle};
use rtt_store::{load_config, DataStore, UtcOffset};

use crate::gate::{GateAction, SharedEngineGate, CAPTION_GATE_DEBOUNCE};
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
    gate: Option<Arc<SharedEngineGate>>,
    captions_thread: GuardedThread,
    pipeline: PipelineHandle,
}

/// Factory closure producing a fresh [`CaptionSource`] each time the caption gate opens (G-3).
pub type CaptionSourceFactory = Box<dyn Fn() -> Box<dyn CaptionSource> + Send>;

struct ActiveCaptionSource {
    stop: StopToken,
    gate_stopped: Arc<AtomicBool>,
    open_sentences: Arc<Mutex<BTreeMap<SentenceId, SentenceUpdate>>>,
    thread: GuardedThread,
}

impl ActiveCaptionSource {
    fn stop_and_join(self) -> (ThreadExit, Vec<SentenceUpdate>) {
        // G-5: Mark intentional gate stop BEFORE signalling StopToken so any trailing
        // Lost/Unavailable status emitted during source teardown is suppressed.
        self.gate_stopped.store(true, Ordering::Release);
        self.stop.stop();
        let exit = self.thread.join();
        let remaining_open = self
            .open_sentences
            .lock()
            .map(|mut map| std::mem::take(&mut *map).into_values().collect())
            .unwrap_or_default();
        (exit, remaining_open)
    }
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
                gate: None,
                captions_thread,
                pipeline,
            },
            command_sink,
        ))
    }

    /// Starts the real `rtt-pipeline` and a gated, supervised [`CaptionSource`] supervisor
    /// controlled by `gate` (G-3 through G-6).
    ///
    /// When `gate.captions()` is `false`, `make_source` is not invoked. Toggling captions on
    /// creates a fresh source via `make_source`; toggling captions off signals its per-source
    /// [`StopToken`], suppresses teardown `Lost`/`Unavailable` statuses, and joins the source
    /// thread. Rapid transitions within 200ms apply only the final state (G-6).
    pub fn start_gated(
        cfg: AssemblyConfig,
        make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>,
        ui_sink: Arc<dyn UiSink>,
        gate: Arc<SharedEngineGate>,
    ) -> io::Result<(Self, UiCommandSink)> {
        let stop = StopToken::new();
        let pipeline_stop = StopToken::new();
        let session_id = cfg.session_id.unwrap_or_else(generate_session_id);
        let store = DataStore::with_offset(&cfg.data_dir, session_id, cfg.utc_offset);

        let mut deps = PipelineDeps::production(
            cfg.config,
            store,
            cfg.translator,
            cfg.reply_suggester,
            Arc::clone(&ui_sink),
            pipeline_stop,
        )
        .with_api_key_state(cfg.has_api_key)
        .with_startup_notices(cfg.startup_notices)
        .with_utc_offset(cfg.utc_offset);
        deps.clock = cfg.clock;
        // L-1: TUI starts with a clean live view (history pruning still runs; window app keeps 300).
        deps.history_load_limit = 0;

        gate.reconcile_mic_effect();
        let pipeline = spawn_pipeline_with_speaker(
            deps,
            gate.translation_switch(),
            gate.speaker_attribution(),
        )?;
        let shared_caption_sink = Arc::new(Mutex::new(pipeline.caption_sink()));
        let pipeline_cmd_sink = pipeline.ui_command_sink();

        let supervisor_stop = stop.clone();
        let supervisor_gate = Arc::clone(&gate);
        let supervisor_ui = Arc::clone(&ui_sink);
        let captions_thread = match spawn_guarded("captions", Arc::clone(&ui_sink), move || {
            run_caption_gate_loop(
                supervisor_gate,
                make_source,
                shared_caption_sink,
                supervisor_ui,
                supervisor_stop,
                CAPTION_GATE_DEBOUNCE,
            );
        }) {
            Ok(handle) => handle,
            Err(err) => {
                stop.stop();
                gate.wake();
                pipeline.join();
                return Err(err);
            }
        };

        let cmd_stop = stop.clone();
        let cmd_gate = Arc::clone(&gate);
        let command_sink: UiCommandSink = Box::new(move |cmd: UiCommand| {
            if cmd == UiCommand::Quit {
                cmd_stop.stop();
                cmd_gate.wake();
            }
            pipeline_cmd_sink(cmd);
        });

        Ok((
            Self {
                stop,
                gate: Some(gate),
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
        if let Some(ref gate) = self.gate {
            gate.wake();
        }
        self.pipeline.stop();
    }

    /// Shuts down and joins threads in order: captions first, then pipeline (flushing storage).
    #[must_use]
    pub fn shutdown(self) -> AssembledShutdownReport {
        log::info!(target: "rtt_app::assembly", "shutting down assembled runtime");
        self.stop.stop();
        if let Some(ref gate) = self.gate {
            gate.shutdown_mic();
            gate.wake();
        }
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

fn run_caption_gate_loop(
    gate: Arc<SharedEngineGate>,
    make_source: CaptionSourceFactory,
    shared_caption_sink: Arc<Mutex<CaptionSink>>,
    ui_sink: Arc<dyn UiSink>,
    global_stop: StopToken,
    debounce: Duration,
) {
    let mut active: Option<ActiveCaptionSource> = None;
    let max_emitted_id = Arc::new(AtomicU64::new(0));

    loop {
        if global_stop.is_stopped() {
            break;
        }

        match gate.next_caption_action(active.is_some(), &global_stop, debounce) {
            GateAction::Shutdown => break,
            GateAction::Start => {
                if active.is_none() && !global_stop.is_stopped() {
                    let run_id_offset = max_emitted_id.load(Ordering::Acquire);
                    active = start_gated_caption_source(
                        make_source.as_ref(),
                        &shared_caption_sink,
                        &ui_sink,
                        &global_stop,
                        run_id_offset,
                        Arc::clone(&max_emitted_id),
                    );
                }
            }
            GateAction::Stop => {
                if let Some(running) = active.take() {
                    let (exit, remaining_open) = running.stop_and_join();
                    if !global_stop.is_stopped() {
                        close_remaining_open_sentences(&shared_caption_sink, remaining_open);
                    }
                    log::info!(
                        target: "rtt_app::captions",
                        "gated caption source stopped (exit={:?})",
                        exit
                    );
                }
            }
        }
    }

    if let Some(running) = active.take() {
        let (exit, _remaining_open) = running.stop_and_join();
        log::info!(
            target: "rtt_app::captions",
            "gated caption source joined on shutdown (exit={:?})",
            exit
        );
    }
}

fn close_remaining_open_sentences(
    shared_caption_sink: &Arc<Mutex<CaptionSink>>,
    remaining_open: Vec<SentenceUpdate>,
) {
    if remaining_open.is_empty() {
        return;
    }
    if let Ok(sink) = shared_caption_sink.lock() {
        for mut update in remaining_open {
            if update.text.trim().is_empty() {
                continue;
            }
            update.phase = Phase::Closed;
            sink(CaptionEvent::Sentence(update));
        }
    }
}

fn start_gated_caption_source(
    make_source: &(dyn Fn() -> Box<dyn CaptionSource> + Send),
    shared_caption_sink: &Arc<Mutex<CaptionSink>>,
    ui_sink: &Arc<dyn UiSink>,
    global_stop: &StopToken,
    run_id_offset: u64,
    max_emitted_id: Arc<AtomicU64>,
) -> Option<ActiveCaptionSource> {
    let source = make_source();
    let source_stop = StopToken::new();
    let gate_stopped = Arc::new(AtomicBool::new(false));
    let open_sentences = Arc::new(Mutex::new(BTreeMap::<SentenceId, SentenceUpdate>::new()));

    let sink_target = Arc::clone(shared_caption_sink);
    let sink_gate_stopped = Arc::clone(&gate_stopped);
    let sink_global_stop = global_stop.clone();
    let sink_open_sentences = Arc::clone(&open_sentences);

    let filtered_sink: CaptionSink = Box::new(move |event: CaptionEvent| {
        // G-5: Intentional gate stop or shutdown is not a source failure; suppress
        // Lost/Unavailable and trailing events once stop has been requested.
        if sink_gate_stopped.load(Ordering::Acquire) || sink_global_stop.is_stopped() {
            return;
        }
        let event = match event {
            CaptionEvent::Status(ref status) => {
                log::info!(target: "rtt_app::captions", "SourceStatus::{status:?}");
                event
            }
            CaptionEvent::Sentence(mut update) => {
                // R1-2: Remap per-run sentence IDs by adding the highest ID emitted by prior
                // runs so IDs never collide inside the pipeline or UI during one app session.
                let remapped_raw = run_id_offset.saturating_add(update.id.0);
                update.id = SentenceId(remapped_raw);
                max_emitted_id.fetch_max(remapped_raw, Ordering::AcqRel);

                if let Ok(mut open) = sink_open_sentences.lock() {
                    match update.phase {
                        Phase::Open => {
                            open.insert(update.id, update.clone());
                        }
                        Phase::Closed => {
                            open.remove(&update.id);
                        }
                    }
                }
                CaptionEvent::Sentence(update)
            }
        };
        if let Ok(sink) = sink_target.lock() {
            sink(event);
        }
    });

    let run_stop = source_stop.clone();
    match spawn_guarded("captions-source", Arc::clone(ui_sink), move || {
        source.run(filtered_sink, run_stop);
    }) {
        Ok(thread) => Some(ActiveCaptionSource {
            stop: source_stop,
            gate_stopped,
            open_sentences,
            thread,
        }),
        Err(err) => {
            log::error!(
                target: "rtt_app::captions",
                "failed to spawn gated caption source thread: {err}"
            );
            None
        }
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

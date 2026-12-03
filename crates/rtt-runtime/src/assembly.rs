//! Headless engine assembly connecting `rtt-store`, `rtt-llm`, `rtt-pipeline`,
//! and a [`CaptionSource`] (T0.7–T0.10).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, DestinationLister, GlossaryEntry,
    LlmAvailability, NoteSink, NoteTaker, NotesExport, Phase, ReplySuggester, ReviewDbLister,
    ReviewTrigger, SecretText, SentenceId, SentenceUpdate, SharedNotesSettings, SharedPriceTable,
    SpeakerEmbedder, SpeakerProfileStore, StopToken, SttBackend, SystemClock, Timestamp,
    Translator, UiCommand, UiCommandSink, UiSink, VaultContextSource,
};
use rtt_diarize::PolyVoiceEmbedder;
use rtt_llm::{resolve_key, KeySource, KeyStore, LlmSwitch, OpenAiClient};
use rtt_notes::{resolve_context_vault, NotesService, ObsidianContextSource};
use rtt_pipeline::{spawn_pipeline_with_prices, PipelineDeps, PipelineHandle};
use rtt_session_core::KeyHint;
use rtt_store::{
    load_config, load_glossary, update_config_keys, DataStore, FileSpeakerStore, UtcOffset,
};

use crate::gate::{GateAction, SharedEngineGate, CAPTION_GATE_DEBOUNCE};
use crate::panic_guard::{spawn_guarded, GuardedThread, ThreadExit};

/// Maximum wait duration for [`NotesService::shutdown`] after pipeline stop (`notes-plan` 4.6).
pub const NOTES_SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

/// Dependencies needed to run the real `rtt-store` + `rtt-pipeline` + `CaptionSource` runtime.
pub struct AssemblyConfig {
    /// Data directory for `config.json`, `usage.json`, `history/`, `window.json`, and `rtt.log`.
    pub data_dir: PathBuf,
    /// Loaded application configuration.
    pub config: Config,
    /// Startup notices (e.g. invalid `config.json` fields) delivered once on pipeline start.
    pub startup_notices: Vec<String>,
    /// Translation service (`LlmSwitch` in production or fake in tests).
    pub translator: Arc<dyn Translator>,
    /// Reply suggestion service (`LlmSwitch` in production or fake in tests).
    pub reply_suggester: Arc<dyn ReplySuggester>,
    /// Notes and summary generator (`LlmSwitch` in production or `NullNoteTaker` in tests).
    pub note_taker: Arc<dyn NoteTaker>,
    /// Hot-swappable notes settings shared with `NotesService`, pipeline, and `SettingsController`.
    pub notes_settings: SharedNotesSettings,
    /// Dynamic LLM key availability probe (`LlmSwitch` in production or `FixedAvailability` in tests).
    pub llm_available: Arc<dyn LlmAvailability>,
    /// Clock injected into `rtt-pipeline`.
    pub clock: Arc<dyn Clock>,
    /// Local UTC offset used for daily usage/history partitioning.
    pub utc_offset: UtcOffset,
    /// Optional explicit session identifier; generated automatically when `None`.
    pub session_id: Option<String>,
    /// Entries loaded from `glossary.json` and fed into live prompts (`m1-context-plan` M1-C5).
    pub glossary: Vec<GlossaryEntry>,
    /// Obsidian vault context source feeding vault glossary and background excerpts into live
    /// prompts; `None` keeps M1-only context (`m2-obsidian-rag-plan` M2-C6).
    pub vault_context: Option<Arc<dyn VaultContextSource>>,
    /// Speaker embedder that turns on M3 diarization together with `speaker_profiles`;
    /// `None` keeps it off.
    pub speaker_embedder: Option<Arc<dyn SpeakerEmbedder>>,
    /// Saved speaker profile store (`speakers.json`) used with `speaker_embedder`.
    pub speaker_profiles: Option<Arc<dyn SpeakerProfileStore>>,
}

/// Speaker embedder and profile store attached to [`AssemblyConfig`] (M3).
pub type DiarizerParts = (
    Option<Arc<dyn SpeakerEmbedder>>,
    Option<Arc<dyn SpeakerProfileStore>>,
);

/// Builds the M3 speaker embedder (model cached in `<data_dir>/models`) and the
/// `<data_dir>/speakers.json` store when `enabled`; `(None, None)` otherwise.
#[must_use]
pub fn build_diarizer(data_dir: &Path, enabled: bool) -> DiarizerParts {
    if !enabled {
        return (None, None);
    }
    (
        Some(Arc::new(PolyVoiceEmbedder::new(data_dir.join("models")))),
        Some(Arc::new(FileSpeakerStore::new(data_dir))),
    )
}

/// Saves the `speaker_diarization` toggle to `config.json`; it applies on the next launch (M3).
///
/// # Errors
/// Returns the store error text when `config.json` cannot be read or written.
pub fn save_speaker_diarization(data_dir: &Path, enabled: bool) -> Result<(), String> {
    update_config_keys(
        data_dir,
        &[("speaker_diarization", serde_json::Value::Bool(enabled))],
    )
    .map_err(|err| err.to_string())
}

/// Saves the caption engine to use on the next launch.
pub fn save_stt_backend(data_dir: &Path, backend: SttBackend) -> Result<(), String> {
    update_config_keys(data_dir, &[("stt_backend", backend.as_str().into())])
        .map_err(|err| err.to_string())
}

/// Resolves the OpenAI credential independently of the translation provider.
/// Called after onboarding so a newly saved OpenAI key is available immediately.
pub fn resolve_openai_stt_key(store: &dyn KeyStore, source: &KeySource) -> Option<SecretText> {
    resolve_key(
        store,
        source,
        &Config {
            provider: rtt_core::Provider::OpenAi,
            ..Config::default()
        },
    )
    .key
    .and_then(|key| SecretText::new(key.expose()))
}

/// Builds a fresh streaming source for this gate opening. Live Captions uses the caller's factory.
pub fn build_streaming_caption_source(
    config: &Config,
    glossary: &[GlossaryEntry],
    gate: &SharedEngineGate,
    openai_key: Option<SecretText>,
    clock: Arc<dyn Clock>,
) -> Option<Box<dyn CaptionSource>> {
    use rtt_stt::{OpenAiSttSource, SonioxSttSource, SttConfig, UnavailableCaptionSource};

    let (key, missing) = match config.stt_backend {
        SttBackend::LiveCaptions => return None,
        SttBackend::OpenAi => (openai_key, "OpenAI API key required for OpenAI Realtime captions (set key in Settings or OPENAI_API_KEY)."),
        SttBackend::Soniox => (
            std::env::var("SONIOX_API_KEY").ok().and_then(SecretText::new),
            "Set SONIOX_API_KEY environment variable to use Soniox captions.",
        ),
    };
    let Some(key) = key else {
        return Some(Box::new(UnavailableCaptionSource::new(missing)));
    };
    let Some(rx) = gate.subscribe_stt_audio() else {
        return Some(Box::new(UnavailableCaptionSource::new(
            "Audio capture unavailable for streaming captions.",
        )));
    };
    let settings = SttConfig {
        model: config.stt_model.clone(),
        terms: glossary
            .iter()
            .take(rtt_stt::MAX_STT_TERMS)
            .map(|entry| entry.term.clone())
            .collect(),
    };
    Some(match config.stt_backend {
        SttBackend::OpenAi => Box::new(OpenAiSttSource::new(key, settings, rx, clock)),
        SttBackend::Soniox => Box::new(SonioxSttSource::new(key, settings, rx, clock)),
        SttBackend::LiveCaptions => unreachable!(),
    })
}

/// Output of [`prepare_assembly`]: runtime config plus shared [`LlmSwitch`],
/// [`SharedPriceTable`], [`SharedNotesSettings`], and initial [`KeyHint`].
pub struct PreparedAssembly {
    /// Assembly configuration passed to [`AssembledRuntime::start_gated_with_prices`].
    pub assembly: AssemblyConfig,
    /// Shared hot-swappable LLM switch wired into `assembly` and [`SettingsController`].
    pub llm_switch: Arc<LlmSwitch>,
    /// Shared hot-swappable price table wired into `CostMeter` and [`SettingsController`] (`price-plan` P-8).
    pub shared_prices: SharedPriceTable,
    /// Shared hot-swappable notes settings wired into `NotesService`, pipeline, and [`SettingsController`].
    pub notes_settings: SharedNotesSettings,
    /// Resolved OpenAI credential shared with transcription when OpenAI handles translation.
    pub openai_stt_key: Option<SecretText>,
    /// Non-secret summary of the API key resolved at startup, if any.
    pub initial_key: Option<KeyHint>,
}

/// Builds the Obsidian vault context source for `config`. `cli_vault` (`rtt --vault`) wins over
/// `context_vault` and the Obsidian export vault; `None` when no vault resolves or it is `"off"`
/// (`m2-obsidian-rag-plan` section 2, M2-C6).
#[must_use]
pub fn build_obsidian_context_source(
    config: &Config,
    cli_vault: Option<&str>,
) -> Option<Arc<dyn VaultContextSource>> {
    let vault = resolve_context_vault(cli_vault, &config.context_vault, &config.notes_export)?;
    let review_folder = match &config.notes_export {
        NotesExport::Obsidian { folder, .. } => Some(folder.clone()),
        _ => None,
    };
    Some(Arc::new(ObsidianContextSource::system(
        vault,
        review_folder,
    )))
}

/// Loads `config.json` and `glossary.json` from `data_dir`, resolves the API key via
/// `key_store` and `key_source`, wraps the resulting [`OpenAiClient`] in a shared [`LlmSwitch`],
/// and constructs a [`PreparedAssembly`] for `rtt` (`onboard-plan` section 3.4).
#[must_use]
pub fn prepare_assembly(
    data_dir: &Path,
    key_store: &dyn KeyStore,
    key_source: KeySource,
) -> PreparedAssembly {
    let loaded = load_config(data_dir);
    let resolved = resolve_key(key_store, &key_source, &loaded.config);
    let mut startup_notices = loaded.notices;
    startup_notices.extend(resolved.notices);
    let loaded_glossary = load_glossary(data_dir);
    startup_notices.extend(loaded_glossary.notices);

    let initial_key = match (&resolved.key, resolved.origin) {
        (Some(key), Some(origin)) => Some(KeyHint {
            provider: loaded.config.provider,
            last4: key.last4(),
            origin,
        }),
        _ => None,
    };

    let openai_stt_key = resolved
        .key
        .as_ref()
        .filter(|_| loaded.config.provider == rtt_core::Provider::OpenAi)
        .and_then(|key| SecretText::new(key.expose()));
    let client = resolved
        .key
        .map(|key| OpenAiClient::new(&loaded.config, KeySource::Static(key)));
    let llm_switch = LlmSwitch::new(client);

    if !llm_switch.available() {
        log::warn!(
            target: "rtt_app::assembly",
            "API key is not configured; running in caption-only mode"
        );
    }

    let shared_prices = SharedPriceTable::new(loaded.config.prices.clone());
    let notes_settings = SharedNotesSettings::new(loaded.config.notes_settings());

    let vault_context = build_obsidian_context_source(&loaded.config, None);
    let (speaker_embedder, speaker_profiles) =
        build_diarizer(data_dir, loaded.config.speaker_diarization);
    let assembly = AssemblyConfig {
        data_dir: data_dir.to_path_buf(),
        config: loaded.config,
        startup_notices,
        translator: Arc::clone(&llm_switch) as Arc<dyn Translator>,
        reply_suggester: Arc::clone(&llm_switch) as Arc<dyn ReplySuggester>,
        note_taker: Arc::clone(&llm_switch) as Arc<dyn NoteTaker>,
        notes_settings: notes_settings.clone(),
        llm_available: Arc::clone(&llm_switch) as Arc<dyn LlmAvailability>,
        clock: Arc::new(SystemClock),
        utc_offset: PipelineDeps::default_utc_offset(),
        session_id: None,
        glossary: loaded_glossary.entries,
        vault_context,
        speaker_embedder,
        speaker_profiles,
    };

    PreparedAssembly {
        assembly,
        llm_switch,
        shared_prices,
        notes_settings,
        initial_key,
        openai_stt_key,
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
/// 4. `NotesService::shutdown(5 s)` flushes local writes and pending exports (`notes-plan` 4.6).
pub struct AssembledRuntime {
    stop: StopToken,
    gate: Arc<SharedEngineGate>,
    captions_thread: GuardedThread,
    pipeline: PipelineHandle,
    notes_service: Arc<NotesService>,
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
        let shared_prices = SharedPriceTable::new(cfg.config.prices.clone());
        Self::start_gated_with_prices(cfg, make_source, ui_sink, gate, shared_prices)
    }

    /// Starts the real `rtt-pipeline` with a shared hot-swappable [`SharedPriceTable`]
    /// (`price-plan` P-8) and a gated, supervised [`CaptionSource`] supervisor.
    ///
    /// Honors [`crate::SAVED_DIR_ENV`] (`RTT_SAVED_DIR`) when set to redirect live Markdown
    /// exports away from `<Documents>\RTT\Saved`.
    pub fn start_gated_with_prices(
        cfg: AssemblyConfig,
        make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>,
        ui_sink: Arc<dyn UiSink>,
        gate: Arc<SharedEngineGate>,
        shared_prices: SharedPriceTable,
    ) -> io::Result<(Self, UiCommandSink)> {
        Self::start_gated_inner(
            cfg,
            make_source,
            ui_sink,
            gate,
            shared_prices,
            crate::resolve_saved_dir_override(),
        )
    }

    /// Starts the real `rtt-pipeline` and gated supervisor with an explicit destination
    /// directory for live Markdown exports (`keep-plan` 3.2, 7).
    pub fn start_gated_with_saved_dir(
        cfg: AssemblyConfig,
        make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>,
        ui_sink: Arc<dyn UiSink>,
        gate: Arc<SharedEngineGate>,
        saved_dir: PathBuf,
    ) -> io::Result<(Self, UiCommandSink)> {
        let shared_prices = SharedPriceTable::new(cfg.config.prices.clone());
        Self::start_gated_inner(
            cfg,
            make_source,
            ui_sink,
            gate,
            shared_prices,
            Some(saved_dir),
        )
    }

    fn start_gated_inner(
        cfg: AssemblyConfig,
        make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>,
        ui_sink: Arc<dyn UiSink>,
        gate: Arc<SharedEngineGate>,
        shared_prices: SharedPriceTable,
        saved_dir: Option<PathBuf>,
    ) -> io::Result<(Self, UiCommandSink)> {
        let stop = StopToken::new();
        let pipeline_stop = StopToken::new();
        let session_id = cfg.session_id.unwrap_or_else(generate_session_id);
        let mut store = DataStore::with_offset(&cfg.data_dir, session_id, cfg.utc_offset);
        if let Some(dir) = saved_dir {
            store = store.with_saved_dir(dir);
        }
        let review_poll_s = cfg.config.review_poll_s;
        let notes_service = NotesService::start(
            cfg.data_dir.clone(),
            cfg.notes_settings.clone(),
            Arc::clone(&ui_sink),
            cfg.utc_offset,
        );
        notes_service.set_review_poll_s(review_poll_s);

        if cfg.config.stt_backend.is_streaming() {
            gate.set_stt_needs_audio(true);
        }
        let mut deps = PipelineDeps::production(
            cfg.config,
            store,
            cfg.translator,
            cfg.reply_suggester,
            Arc::clone(&ui_sink),
            pipeline_stop,
        )
        .with_llm_available(cfg.llm_available)
        .with_startup_notices(cfg.startup_notices)
        .with_utc_offset(cfg.utc_offset)
        .with_languages(gate.language_view())
        .with_translate_me(gate.translate_me_flag())
        .with_note_taker(cfg.note_taker)
        .with_note_sink(Arc::clone(&notes_service) as Arc<dyn NoteSink>)
        .with_notes_settings(cfg.notes_settings)
        .with_glossary(cfg.glossary);
        if let Some(source) = cfg.vault_context {
            deps = deps.with_vault_context(source);
        }
        let diarizer = cfg.speaker_embedder.zip(cfg.speaker_profiles);
        gate.set_diarization_enabled(diarizer.is_some());
        if let Some((embedder, profiles)) = diarizer {
            deps = deps.with_diarizer(embedder, profiles);
        }
        deps.clock = cfg.clock;
        // L-1: Start with a clean live view while history retention pruning still runs.
        deps.history_load_limit = 0;

        gate.reconcile_mic_effect();
        let pipeline = match spawn_pipeline_with_prices(
            deps,
            gate.translation_switch(),
            gate.speaker_attribution(),
            shared_prices,
        ) {
            Ok(handle) => handle,
            Err(err) => {
                notes_service.shutdown(NOTES_SHUTDOWN_WAIT);
                return Err(err);
            }
        };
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
                notes_service.shutdown(NOTES_SHUTDOWN_WAIT);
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
                gate,
                captions_thread,
                pipeline,
                notes_service,
            },
            command_sink,
        ))
    }

    /// Returns the [`DestinationLister`] backed by this runtime's [`NotesService`].
    #[must_use]
    pub fn destination_lister(&self) -> Arc<dyn DestinationLister> {
        Arc::clone(&self.notes_service) as Arc<dyn DestinationLister>
    }

    /// Returns the [`ReviewDbLister`] backed by this runtime's [`NotesService`] (`review-plan` 4.3).
    #[must_use]
    pub fn review_db_lister(&self) -> Arc<dyn ReviewDbLister> {
        Arc::clone(&self.notes_service) as Arc<dyn ReviewDbLister>
    }

    /// Returns the [`ReviewTrigger`] backed by this runtime's [`NotesService`] (`review-plan` 4.3).
    #[must_use]
    pub fn review_trigger(&self) -> Arc<dyn ReviewTrigger> {
        Arc::clone(&self.notes_service) as Arc<dyn ReviewTrigger>
    }

    /// Shuts down and joins threads in order: captions first, then pipeline (flushing storage),
    /// then [`NotesService::shutdown`] (up to 5 s).
    #[must_use]
    pub fn shutdown(self) -> AssembledShutdownReport {
        log::info!(target: "rtt_app::assembly", "shutting down assembled runtime");
        self.stop.stop();
        self.gate.shutdown_mic();
        self.gate.wake();
        let captions = self.captions_thread.join();
        self.pipeline.join();
        self.notes_service.shutdown(NOTES_SHUTDOWN_WAIT);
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
                    if active.is_some() {
                        gate.set_source_running(true);
                    }
                }
            }
            GateAction::Stop => {
                if let Some(running) = active.take() {
                    let (exit, remaining_open) = running.stop_and_join();
                    gate.set_source_running(false);
                    if !global_stop.is_stopped() {
                        close_remaining_open_sentences(&shared_caption_sink, remaining_open);
                        gate.apply_pending_locale_if_offline();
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
        gate.set_source_running(false);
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
            CaptionEvent::AudioBilled { .. } => event,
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

    use rtt_llm::{ApiKey, MemoryKeyStore};

    use super::*;

    #[test]
    fn streaming_source_reports_missing_credentials_and_audio() {
        // Isolate the Soniox environment lookup without changing the parent test process.
        if std::env::var_os("SONIOX_API_KEY").is_some() {
            assert!(std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "assembly::tests::streaming_source_reports_missing_credentials_and_audio"
                ])
                .env_remove("SONIOX_API_KEY")
                .status()
                .unwrap()
                .success());
            return;
        }
        let gate = SharedEngineGate::default();
        let mut config = Config::default();
        assert!(
            build_streaming_caption_source(&config, &[], &gate, None, Arc::new(SystemClock))
                .is_none()
        );
        for (backend, key, message) in [
            (SttBackend::OpenAi, None, "OpenAI API key required"),
            (SttBackend::Soniox, None, "Set SONIOX_API_KEY"),
            (
                SttBackend::OpenAi,
                SecretText::new("test"),
                "Audio capture unavailable",
            ),
        ] {
            config.stt_backend = backend;
            let source =
                build_streaming_caption_source(&config, &[], &gate, key, Arc::new(SystemClock))
                    .unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let stop = StopToken::new();
            stop.stop();
            source.run(Box::new(move |event| tx.send(event).unwrap()), stop);
            assert!(
                matches!(rx.recv().unwrap(), CaptionEvent::Status(rtt_core::SourceStatus::Unavailable { reason }) if reason.starts_with(message))
            );
        }
    }

    #[test]
    fn resolves_only_openai_credentials_for_transcription() {
        use rtt_core::Provider;
        use rtt_llm::StoredKey;
        let env = KeySource::Static(ApiKey::new("fallback").unwrap());
        let store = MemoryKeyStore::with_key(StoredKey {
            provider: Provider::Gemini,
            key: ApiKey::new("gemini").unwrap(),
        });
        assert!(resolve_openai_stt_key(&store, &KeySource::Missing).is_none());
        assert_eq!(
            resolve_openai_stt_key(&store, &env),
            SecretText::new("fallback")
        );
        store
            .save(&StoredKey {
                provider: Provider::OpenAi,
                key: ApiKey::new("stored").unwrap(),
            })
            .unwrap();
        assert_eq!(
            resolve_openai_stt_key(&store, &env),
            SecretText::new("stored")
        );
    }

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

        let store = MemoryKeyStore::new();
        let without_key = prepare_assembly(&dir, &store, KeySource::Missing);
        assert_eq!(without_key.assembly.data_dir, dir);
        assert_eq!(without_key.assembly.config.hotkey, "ctrl+shift+k");
        assert!(!without_key.assembly.llm_available.available());
        assert!(!without_key.llm_switch.available());
        assert!(without_key.initial_key.is_none());
        assert!(!without_key.assembly.startup_notices.is_empty());

        let key = ApiKey::new("sk-test-placeholder").expect("valid test key");
        let with_key = prepare_assembly(&dir, &store, KeySource::Static(key));
        assert!(with_key.assembly.llm_available.available());
        assert!(with_key.llm_switch.available());
        assert_eq!(
            with_key.initial_key.as_ref().map(|k| k.last4.as_str()),
            Some("lder")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

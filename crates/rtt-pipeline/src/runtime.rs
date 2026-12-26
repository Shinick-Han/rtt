//! Runtime loop, thread spawners, synchronous test driver, and public handle for `rtt`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rtt_core::{
    CaptionEvent, CaptionSink, Clock, Config, FixedAvailability, FixedLanguages, GlossaryEntry,
    LanguageSettings, LanguageView, LlmAvailability, NoteSink, NoteTaker, NotesExport,
    NotesSettings, NullNoteSink, NullNoteTaker, ReplySuggester, SharedNotesSettings,
    SharedPriceTable, SpeakerEmbedder, SpeakerProfileStore, StopToken, SystemClock, Translator,
    UiCommand, UiCommandSink, UiSink, VaultContextSource,
};
use rtt_session_core::{MicCaptionMode, SharedSonioxKey};
use rtt_store::{local_utc_offset, DataStore, UtcOffset};

use crate::engine::{
    PipelineAction, PipelineEngine, PipelineInput, TranslateKind, TranslationSwitch,
    DEFAULT_HISTORY_LOAD_LIMIT,
};
use crate::notes::load_annotations_in_range;
use crate::speaker::SpeakerAttribution;

const LOOP_TICK_SLICE: Duration = Duration::from_millis(50);

/// Logical lane for background worker execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerKind {
    /// Serial closed-sentence translation lane (P1).
    TranslateClosed,
    /// Single-flight open-sentence partial translation lane (P4).
    TranslatePartial,
    /// Dedicated reply-suggestion lane separate from translation (R5).
    Reply,
    /// Dedicated live keynotes and summary lane separate from translation and replies (N-E3).
    Notes,
}

/// Injectable task execution strategy for running blocking LLM calls off the pipeline thread.
pub trait WorkerSpawner: Send + Sync {
    /// Schedules `task` on the lane identified by `kind`.
    fn spawn(&self, kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>);

    /// Schedules a Say compose task on the compose lane (`say-plan` C-2).
    ///
    /// Defaults to forwarding to [`WorkerSpawner::spawn`] on [`WorkerKind::TranslateClosed`].
    fn spawn_compose(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        self.spawn(WorkerKind::TranslateClosed, task);
    }

    /// Schedules a disk I/O task (older history read or live Markdown export) off the pipeline
    /// thread (`keep-plan` 3.2).
    ///
    /// Defaults to forwarding to [`WorkerSpawner::spawn`] on [`WorkerKind::Notes`].
    fn spawn_io(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        self.spawn(WorkerKind::Notes, task);
    }

    /// Schedules a speaker model warm-up or embedding task (M3).
    ///
    /// Defaults to forwarding to [`WorkerSpawner::spawn_io`].
    fn spawn_diarize(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        self.spawn_io(task);
    }
}

type WorkerTask = Box<dyn FnOnce() + Send + 'static>;
type WorkerSlot = Mutex<Option<Sender<WorkerTask>>>;

/// Production [`WorkerSpawner`] backed by dedicated OS threads (closed, partial, reply, notes,
/// plus 2 concurrent compose workers).
///
/// Keeping dedicated threads per lane preserves HTTP keep-alive connections inside `rtt-llm`
/// while ensuring partial translation, closed translation, reply generation, notes, and Say
/// compose requests never block one another (R5, N-E3, `say-plan` C-2).
pub struct ThreadSpawner {
    closed_tx: WorkerSlot,
    partial_tx: WorkerSlot,
    reply_tx: WorkerSlot,
    notes_tx: WorkerSlot,
    compose_tx: WorkerSlot,
    io_tx: WorkerSlot,
    diarize_tx: WorkerSlot,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl ThreadSpawner {
    /// Spawns the dedicated worker threads (including 2 concurrent compose workers, 1 I/O worker
    /// and 1 speaker diarization worker).
    #[must_use]
    pub fn new() -> Self {
        let (closed_tx, closed_rx) = mpsc::channel::<WorkerTask>();
        let (partial_tx, partial_rx) = mpsc::channel::<WorkerTask>();
        let (reply_tx, reply_rx) = mpsc::channel::<WorkerTask>();
        let (notes_tx, notes_rx) = mpsc::channel::<WorkerTask>();
        let (compose_tx, compose_rx) = mpsc::channel::<WorkerTask>();
        let (io_tx, io_rx) = mpsc::channel::<WorkerTask>();
        let (diarize_tx, diarize_rx) = mpsc::channel::<WorkerTask>();
        let compose_rx = Arc::new(Mutex::new(compose_rx));

        let mut handles = Vec::with_capacity(8);
        for (name, rx) in [
            ("rtt-translate-closed", closed_rx),
            ("rtt-translate-partial", partial_rx),
            ("rtt-reply", reply_rx),
            ("rtt-notes", notes_rx),
            ("rtt-io", io_rx),
            ("rtt-diarize", diarize_rx),
        ] {
            match thread::Builder::new()
                .name(name.to_string())
                .spawn(move || {
                    while let Ok(task) = rx.recv() {
                        task();
                    }
                }) {
                Ok(h) => handles.push(h),
                Err(err) => log::error!("failed to spawn worker thread {name}: {err}"),
            }
        }
        for name in ["rtt-compose-1", "rtt-compose-2"] {
            let rx = Arc::clone(&compose_rx);
            match thread::Builder::new()
                .name(name.to_string())
                .spawn(move || loop {
                    let next = {
                        let Ok(guard) = rx.lock() else {
                            break;
                        };
                        guard.recv()
                    };
                    match next {
                        Ok(task) => task(),
                        Err(_) => break,
                    }
                }) {
                Ok(h) => handles.push(h),
                Err(err) => log::error!("failed to spawn worker thread {name}: {err}"),
            }
        }

        Self {
            closed_tx: Mutex::new(Some(closed_tx)),
            partial_tx: Mutex::new(Some(partial_tx)),
            reply_tx: Mutex::new(Some(reply_tx)),
            notes_tx: Mutex::new(Some(notes_tx)),
            compose_tx: Mutex::new(Some(compose_tx)),
            io_tx: Mutex::new(Some(io_tx)),
            diarize_tx: Mutex::new(Some(diarize_tx)),
            handles: Mutex::new(handles),
        }
    }

    /// Closes all worker channels and joins their OS threads.
    pub fn shutdown_and_join(&self) {
        if let Ok(mut guard) = self.closed_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.partial_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.reply_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.notes_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.compose_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.io_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.diarize_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.handles.lock() {
            for handle in guard.drain(..) {
                let _ = handle.join();
            }
        }
    }
}

impl Default for ThreadSpawner {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerSpawner for ThreadSpawner {
    fn spawn(&self, kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>) {
        let slot = match kind {
            WorkerKind::TranslateClosed => &self.closed_tx,
            WorkerKind::TranslatePartial => &self.partial_tx,
            WorkerKind::Reply => &self.reply_tx,
            WorkerKind::Notes => &self.notes_tx,
        };
        if let Ok(guard) = slot.lock() {
            if let Some(ref tx) = *guard {
                if tx.send(task).is_err() {
                    log::warn!("worker channel closed for lane {kind:?}");
                }
            }
        }
    }

    fn spawn_compose(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(guard) = self.compose_tx.lock() {
            if let Some(ref tx) = *guard {
                if tx.send(task).is_err() {
                    log::warn!("worker channel closed for compose lane");
                }
            }
        }
    }

    fn spawn_io(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(guard) = self.io_tx.lock() {
            if let Some(ref tx) = *guard {
                if tx.send(task).is_err() {
                    log::warn!("worker channel closed for io lane");
                }
            }
        }
    }

    fn spawn_diarize(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(guard) = self.diarize_tx.lock() {
            if let Some(ref tx) = *guard {
                if tx.send(task).is_err() {
                    log::warn!("worker channel closed for diarize lane");
                }
            }
        }
    }
}

/// Deterministic [`WorkerSpawner`] that executes tasks immediately on the calling thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct InlineSpawner;

impl WorkerSpawner for InlineSpawner {
    fn spawn(&self, _kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>) {
        task();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManualLane {
    Kind(WorkerKind),
    Compose,
    Io,
}

type PendingTask = (ManualLane, Box<dyn FnOnce() + Send + 'static>);

/// Deterministic [`WorkerSpawner`] that queues tasks for explicit step-by-step execution in tests.
#[derive(Default)]
pub struct ManualSpawner {
    tasks: Mutex<VecDeque<PendingTask>>,
}

impl ManualSpawner {
    /// Creates an empty manual spawner.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of queued tasks waiting to be run.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.tasks.lock().map(|g| g.len()).unwrap_or(0)
    }

    /// Returns the number of queued tasks belonging to `kind`.
    #[must_use]
    pub fn pending_count_of(&self, kind: WorkerKind) -> usize {
        self.tasks
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|(lane, _)| *lane == ManualLane::Kind(kind))
                    .count()
            })
            .unwrap_or(0)
    }

    /// Returns the number of queued Say compose tasks waiting to be run.
    #[must_use]
    pub fn pending_compose_count(&self) -> usize {
        self.tasks
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|(lane, _)| *lane == ManualLane::Compose)
                    .count()
            })
            .unwrap_or(0)
    }

    /// Returns the number of queued storage I/O tasks waiting to be run.
    #[must_use]
    pub fn pending_io_count(&self) -> usize {
        self.tasks
            .lock()
            .map(|g| g.iter().filter(|(lane, _)| *lane == ManualLane::Io).count())
            .unwrap_or(0)
    }

    /// Runs the oldest queued task (FIFO). Returns `true` if a task was executed.
    pub fn run_next(&self) -> bool {
        let next = self.tasks.lock().ok().and_then(|mut g| g.pop_front());
        match next {
            Some((_, task)) => {
                task();
                true
            }
            None => false,
        }
    }

    /// Runs the oldest queued task belonging to `kind`. Returns `true` if a matching task ran.
    pub fn run_next_of(&self, kind: WorkerKind) -> bool {
        let next = self.tasks.lock().ok().and_then(|mut g| {
            let pos = g
                .iter()
                .position(|(lane, _)| *lane == ManualLane::Kind(kind))?;
            g.remove(pos)
        });
        match next {
            Some((_, task)) => {
                task();
                true
            }
            None => false,
        }
    }

    /// Runs the oldest queued Say compose task. Returns `true` if a compose task ran.
    pub fn run_next_compose(&self) -> bool {
        let next = self.tasks.lock().ok().and_then(|mut g| {
            let pos = g
                .iter()
                .position(|(lane, _)| *lane == ManualLane::Compose)?;
            g.remove(pos)
        });
        match next {
            Some((_, task)) => {
                task();
                true
            }
            None => false,
        }
    }

    /// Runs the oldest queued storage I/O task. Returns `true` if an I/O task ran.
    pub fn run_next_io(&self) -> bool {
        let next = self.tasks.lock().ok().and_then(|mut g| {
            let pos = g.iter().position(|(lane, _)| *lane == ManualLane::Io)?;
            g.remove(pos)
        });
        match next {
            Some((_, task)) => {
                task();
                true
            }
            None => false,
        }
    }

    /// Runs all currently queued tasks in FIFO order. Returns how many ran.
    pub fn run_all(&self) -> usize {
        let mut ran = 0;
        while self.run_next() {
            ran += 1;
        }
        ran
    }
}

impl WorkerSpawner for ManualSpawner {
    fn spawn(&self, kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(mut guard) = self.tasks.lock() {
            guard.push_back((ManualLane::Kind(kind), task));
        }
    }

    fn spawn_compose(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(mut guard) = self.tasks.lock() {
            guard.push_back((ManualLane::Compose, task));
        }
    }

    fn spawn_io(&self, task: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(mut guard) = self.tasks.lock() {
            guard.push_back((ManualLane::Io, task));
        }
    }
}

/// Components assembled by `rtt-runtime` (or tests) to construct and run a pipeline.
pub struct PipelineDeps {
    /// Loaded application configuration.
    pub config: Config,
    /// Optional local data store (`None` disables disk persistence in pure tests).
    pub store: Option<DataStore>,
    /// Translation provider (`rtt-llm` or fake).
    pub translator: Arc<dyn Translator>,
    /// Streaming reply suggestion provider (`rtt-llm` or fake).
    pub reply_suggester: Arc<dyn ReplySuggester>,
    /// Non-blocking UI update sink (`rtt-tui` or recording sink).
    pub ui: Arc<dyn UiSink>,
    /// Clock used for scheduling, cost metering, and midnight rollover.
    pub clock: Arc<dyn Clock>,
    /// Local UTC offset used for daily history and usage keys.
    pub utc_offset: UtcOffset,
    /// Cooperative shutdown token shared with the host application.
    pub stop: StopToken,
    /// Dynamic LLM key availability checked before dispatching requests (`onboard-plan` 3.4).
    pub llm_available: Arc<dyn LlmAvailability>,
    /// Notices collected before pipeline start (e.g., from `load_config`).
    pub startup_notices: Vec<String>,
    /// Number of recent history entries pushed via `UiUpdate::HistoryLoaded` (T4.6).
    pub history_load_limit: usize,
    /// Read side of the active caption/translation languages (`lang-plan` 3.4).
    pub languages: Arc<dyn LanguageView>,
    /// Notes and summary generator (`LlmSwitch` in production or `NullNoteTaker` in tests).
    pub note_taker: Arc<dyn NoteTaker>,
    /// Non-blocking sink for note lifecycle events (`NotesService` in production or `NullNoteSink` in tests).
    pub note_sink: Arc<dyn NoteSink>,
    /// Hot-swappable notes settings shared with settings and exporter.
    pub notes: SharedNotesSettings,
    /// Optional live `speaker.translate_me` flag overriding `SpeakerParams.translate_me` (LF-M1).
    pub translate_me: Option<Arc<AtomicBool>>,
    /// Local `glossary.json` entries fed into live prompts (`m1-context-plan` M1-C4).
    pub glossary: Vec<GlossaryEntry>,
    /// Optional vault glossary and background source (`m2-obsidian-rag-plan` M2-C5); `None`
    /// keeps M1-only prompts with zero vault calls.
    pub vault_context: Option<Arc<dyn VaultContextSource>>,
    /// Optional speaker embedder (M3); diarization runs only when this and
    /// `speaker_profiles` are both set.
    pub speaker_embedder: Option<Arc<dyn SpeakerEmbedder>>,
    /// Optional saved speaker profile store (M3).
    pub speaker_profiles: Option<Arc<dyn SpeakerProfileStore>>,
    /// Live [`MicCaptionMode`] as `u8`; `Room` separates local speakers by voice.
    pub mic_caption_mode: Arc<AtomicU8>,
    /// Live `soniox_native_translate` flag.
    pub soniox_native_translate: Arc<AtomicBool>,
    /// Soniox key shared with the caption source.
    pub soniox_key: SharedSonioxKey,
}

impl PipelineDeps {
    /// Builds [`PipelineDeps`] with production defaults (`SystemClock`, local UTC offset,
    /// `llm_available = FixedAvailability(true)`, `history_load_limit = 300`, English -> Korean
    /// languages, `NullNoteTaker`, `NullNoteSink`, and live notes disabled).
    #[must_use]
    pub fn production(
        config: Config,
        store: DataStore,
        translator: Arc<dyn Translator>,
        reply_suggester: Arc<dyn ReplySuggester>,
        ui: Arc<dyn UiSink>,
        stop: StopToken,
    ) -> Self {
        let utc_offset = store.utc_offset();
        Self {
            config,
            store: Some(store),
            translator,
            reply_suggester,
            ui,
            clock: Arc::new(SystemClock),
            utc_offset,
            stop,
            llm_available: Arc::new(FixedAvailability(true)),
            startup_notices: Vec::new(),
            history_load_limit: DEFAULT_HISTORY_LOAD_LIMIT,
            languages: Arc::new(FixedLanguages(LanguageSettings::default())),
            note_taker: Arc::new(NullNoteTaker),
            note_sink: Arc::new(NullNoteSink),
            notes: SharedNotesSettings::new(NotesSettings {
                enabled: false,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            }),
            translate_me: None,
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            mic_caption_mode: Arc::new(AtomicU8::new(MicCaptionMode::Off as u8)),
            soniox_native_translate: Arc::new(AtomicBool::new(false)),
            soniox_key: SharedSonioxKey::default(),
        }
    }

    /// Attaches the live [`MicCaptionMode`] shared with the engine gate.
    #[must_use]
    pub fn with_mic_caption_mode(mut self, mode: Arc<AtomicU8>) -> Self {
        self.mic_caption_mode = mode;
        self
    }

    /// Attaches the live native-translation flag and Soniox key.
    #[must_use]
    pub fn with_soniox_native(mut self, flag: Arc<AtomicBool>, key: SharedSonioxKey) -> Self {
        self.soniox_native_translate = flag;
        self.soniox_key = key;
        self
    }

    /// Attaches the speaker embedder and saved profile store that enable diarization (M3).
    #[must_use]
    pub fn with_diarizer(
        mut self,
        embedder: Arc<dyn SpeakerEmbedder>,
        store: Arc<dyn SpeakerProfileStore>,
    ) -> Self {
        self.speaker_embedder = Some(embedder);
        self.speaker_profiles = Some(store);
        self
    }

    /// Overrides the live `speaker.translate_me` flag read by [`PipelineEngine`] (LF-M1).
    #[must_use]
    pub fn with_translate_me(mut self, flag: Arc<AtomicBool>) -> Self {
        self.translate_me = Some(flag);
        self
    }

    /// Attaches local `glossary.json` entries fed into live prompts (M1-C4).
    #[must_use]
    pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self {
        self.glossary = glossary;
        self
    }

    /// Attaches a vault glossary and background source (M2-C5).
    #[must_use]
    pub fn with_vault_context(mut self, source: Arc<dyn VaultContextSource>) -> Self {
        self.vault_context = Some(source);
        self
    }

    /// Overrides the [`NoteTaker`] used for keynotes and summaries.
    #[must_use]
    pub fn with_note_taker(mut self, note_taker: Arc<dyn NoteTaker>) -> Self {
        self.note_taker = note_taker;
        self
    }

    /// Overrides the [`NoteSink`] receiving note lifecycle events.
    #[must_use]
    pub fn with_note_sink(mut self, note_sink: Arc<dyn NoteSink>) -> Self {
        self.note_sink = note_sink;
        self
    }

    /// Overrides the shared [`SharedNotesSettings`] read by the pipeline.
    #[must_use]
    pub fn with_notes_settings(mut self, notes: SharedNotesSettings) -> Self {
        self.notes = notes;
        self
    }

    /// Overrides the [`LlmAvailability`] probe used by the pipeline.
    #[must_use]
    pub fn with_llm_available(mut self, llm_available: Arc<dyn LlmAvailability>) -> Self {
        self.llm_available = llm_available;
        self
    }

    /// Attaches startup notices (such as `config.json` load warnings).
    #[must_use]
    pub fn with_startup_notices(mut self, notices: Vec<String>) -> Self {
        self.startup_notices = notices;
        self
    }

    /// Overrides the local UTC offset (useful for deterministic timezone tests).
    #[must_use]
    pub fn with_utc_offset(mut self, offset: UtcOffset) -> Self {
        self.utc_offset = offset;
        self
    }

    /// Overrides the [`LanguageView`] used when building translation and reply requests.
    #[must_use]
    pub fn with_languages(mut self, languages: Arc<dyn LanguageView>) -> Self {
        self.languages = languages;
        self
    }

    /// Overrides the destination directory used by live Markdown export (`SaveLive`) on the
    /// attached [`DataStore`], if any.
    #[must_use]
    pub fn with_saved_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        if let Some(store) = self.store {
            self.store = Some(store.with_saved_dir(dir));
        }
        self
    }

    /// Returns the system's local UTC offset.
    #[must_use]
    pub fn default_utc_offset() -> UtcOffset {
        local_utc_offset()
    }
}

/// Handle returned by [`spawn_pipeline`] for feeding events/commands and stopping the pipeline.
pub struct PipelineHandle {
    tx: Sender<PipelineInput>,
    stop: StopToken,
    flush_stop: StopToken,
    spawner: Arc<ThreadSpawner>,
    thread: Option<JoinHandle<()>>,
}

impl PipelineHandle {
    /// Creates a non-blocking [`CaptionSink`] wired to this pipeline's input queue.
    pub fn caption_sink(&self) -> CaptionSink {
        let tx = self.tx.clone();
        Box::new(move |ev| {
            let _ = tx.send(PipelineInput::Caption(ev));
        })
    }

    /// Creates a non-blocking [`UiCommandSink`] wired to this pipeline's input queue.
    pub fn ui_command_sink(&self) -> UiCommandSink {
        let tx = self.tx.clone();
        let flush_stop = self.flush_stop.clone();
        Box::new(move |cmd| {
            if cmd == UiCommand::Quit {
                flush_stop.stop();
            }
            let _ = tx.send(PipelineInput::Ui(cmd));
        })
    }

    /// Pushes a [`CaptionEvent`] directly into the pipeline queue without blocking.
    pub fn send_caption(&self, event: CaptionEvent) {
        let _ = self.tx.send(PipelineInput::Caption(event));
    }

    /// Pushes a [`UiCommand`] directly into the pipeline queue without blocking.
    pub fn send_command(&self, cmd: UiCommand) {
        if cmd == UiCommand::Quit {
            self.flush_stop.stop();
        }
        let _ = self.tx.send(PipelineInput::Ui(cmd));
    }

    /// Requests graceful shutdown of the pipeline loop.
    pub fn stop(&self) {
        self.flush_stop.stop();
        self.stop.stop();
        let _ = self.tx.send(PipelineInput::Tick);
    }

    /// Signals stop (if not already stopped) and joins the pipeline and worker threads.
    pub fn join(mut self) {
        self.stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.spawner.shutdown_and_join();
    }
}

/// Spawns the single-threaded pipeline loop and dedicated LLM worker threads.
///
/// The pipeline loop checks `deps.stop` every 50ms and shuts down cleanly within 500ms (C-RT-2),
/// flushing `usage.json` before exiting.
pub fn spawn_pipeline(deps: PipelineDeps) -> std::io::Result<PipelineHandle> {
    spawn_pipeline_gated(deps, TranslationSwitch::enabled())
}

/// Spawns the single-threaded pipeline loop with a shared runtime [`TranslationSwitch`] (G-1, G-2).
///
/// When `translation_switch` is disabled, partial and closed translation requests are skipped,
/// in-flight translation jobs are cancelled/dropped, closed sentences emit `EntryState::Done`
/// with `translation: None` and are still saved to history, and reply suggestions continue to
/// work normally.
pub fn spawn_pipeline_gated(
    deps: PipelineDeps,
    translation_switch: TranslationSwitch,
) -> std::io::Result<PipelineHandle> {
    spawn_pipeline_with_speaker(deps, translation_switch, None)
}

/// Spawns the single-threaded pipeline loop with a shared [`TranslationSwitch`] and optional
/// [`SpeakerAttribution`] dependencies (G-1, G-2, SP-1..SP-9, RT-2, RT-3).
pub fn spawn_pipeline_with_speaker(
    deps: PipelineDeps,
    translation_switch: TranslationSwitch,
    speaker_attribution: Option<SpeakerAttribution>,
) -> std::io::Result<PipelineHandle> {
    let shared_prices = SharedPriceTable::new(deps.config.prices.clone());
    spawn_pipeline_with_prices(deps, translation_switch, speaker_attribution, shared_prices)
}

/// Builds the engine wiring shared by the threaded runtime and [`PipelineDriver`]
/// (`tidy-plan` T-2). Does not call `start()`.
fn build_engine(
    deps: PipelineDeps,
    translation_switch: TranslationSwitch,
    speaker_attribution: Option<SpeakerAttribution>,
    shared_prices: SharedPriceTable,
    flush_stop: StopToken,
) -> PipelineEngine {
    let mut engine = PipelineEngine::new(
        deps.config,
        deps.clock,
        deps.ui,
        deps.store,
        deps.utc_offset,
        deps.llm_available.available(),
        deps.startup_notices,
    )
    .with_stop_tokens(deps.stop, flush_stop)
    .with_llm_available(deps.llm_available)
    .with_history_load_limit(deps.history_load_limit)
    .with_translation_switch(translation_switch)
    .with_languages(deps.languages)
    .with_shared_prices(shared_prices)
    .with_note_sink(deps.note_sink)
    .with_notes_settings(deps.notes)
    .with_glossary(deps.glossary)
    .with_vault_context_enabled(deps.vault_context.is_some())
    .with_mic_caption_mode(deps.mic_caption_mode)
    .with_soniox_native(deps.soniox_native_translate, deps.soniox_key);
    if let Some((embedder, store)) = deps.speaker_embedder.zip(deps.speaker_profiles) {
        engine = engine.with_diarizer(embedder, store);
    }
    if let Some(attr) = speaker_attribution {
        engine = engine.with_speaker_attribution(attr);
    }
    if let Some(flag) = deps.translate_me {
        engine = engine.with_translate_me(flag);
    }
    engine
}

/// Spawns the single-threaded pipeline loop with a shared [`TranslationSwitch`], optional
/// [`SpeakerAttribution`], and a live [`SharedPriceTable`] (`price-plan` P-8).
pub fn spawn_pipeline_with_prices(
    deps: PipelineDeps,
    translation_switch: TranslationSwitch,
    speaker_attribution: Option<SpeakerAttribution>,
    shared_prices: SharedPriceTable,
) -> std::io::Result<PipelineHandle> {
    let (tx, rx) = mpsc::channel::<PipelineInput>();
    let spawner = Arc::new(ThreadSpawner::new());
    let stop = deps.stop.clone();
    let flush_stop = StopToken::new();

    let loop_tx = tx.clone();
    let loop_stop = stop.clone();
    let loop_spawner: Arc<dyn WorkerSpawner> = Arc::clone(&spawner) as Arc<dyn WorkerSpawner>;
    let translator = Arc::clone(&deps.translator);
    let reply_suggester = Arc::clone(&deps.reply_suggester);
    let note_taker = Arc::clone(&deps.note_taker);
    let vault_context = deps.vault_context.clone();
    let diarizer = diarizer_of(&deps);

    let mut engine = build_engine(
        deps,
        translation_switch,
        speaker_attribution,
        shared_prices,
        flush_stop.clone(),
    );

    let handle = thread::Builder::new()
        .name("rtt-pipeline".to_string())
        .spawn(move || {
            engine.start();
            // Emit initial stats right away once started if needed, or on first tick.
            while !loop_stop.is_stopped() {
                let input = match rx.recv_timeout(LOOP_TICK_SLICE) {
                    Ok(PipelineInput::Tick) | Err(RecvTimeoutError::Timeout)
                        if loop_stop.is_stopped() =>
                    {
                        break
                    }
                    Ok(ev) => ev,
                    Err(RecvTimeoutError::Timeout) => PipelineInput::Tick,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                let actions = engine.handle(input);
                let mut should_stop = false;
                for action in actions {
                    if dispatch_action(
                        action,
                        &loop_tx,
                        &translator,
                        &reply_suggester,
                        &note_taker,
                        vault_context.as_ref(),
                        diarizer.as_ref(),
                        loop_spawner.as_ref(),
                    ) {
                        should_stop = true;
                    }
                }
                if should_stop {
                    loop_stop.stop();
                    break;
                }
            }
            // Mark the tail of events already queued when stop took effect, then credit billed audio up to it.
            let _ = loop_tx.send(PipelineInput::Tick);
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    PipelineInput::Tick => break,
                    PipelineInput::Caption(CaptionEvent::AudioBilled { .. }) => {
                        let _ = engine.handle(ev);
                    }
                    _ => {}
                }
            }
            engine.shutdown();
        })?;

    Ok(PipelineHandle {
        tx,
        stop,
        flush_stop,
        spawner,
        thread: Some(handle),
    })
}

/// Synchronous, deterministic test harness driving [`PipelineEngine`] with an injected
/// [`WorkerSpawner`] and [`Clock`] without spawning OS threads or waiting for real time.
pub struct PipelineDriver<S: WorkerSpawner> {
    engine: PipelineEngine,
    translator: Arc<dyn Translator>,
    reply_suggester: Arc<dyn ReplySuggester>,
    note_taker: Arc<dyn NoteTaker>,
    vault_context: Option<Arc<dyn VaultContextSource>>,
    diarizer: Option<Diarizer>,
    spawner: Arc<S>,
    tx: Sender<PipelineInput>,
    rx: mpsc::Receiver<PipelineInput>,
    shutdown_requested: bool,
}

impl<S: WorkerSpawner> PipelineDriver<S> {
    /// Creates a synchronous driver and runs startup initialization (`HistoryLoaded`, etc.).
    #[must_use]
    pub fn new(deps: PipelineDeps, spawner: Arc<S>) -> Self {
        Self::new_gated(deps, spawner, TranslationSwitch::enabled())
    }

    /// Creates a synchronous driver wired to a shared runtime [`TranslationSwitch`] (G-1, G-2).
    #[must_use]
    pub fn new_gated(
        deps: PipelineDeps,
        spawner: Arc<S>,
        translation_switch: TranslationSwitch,
    ) -> Self {
        Self::new_with_speaker(deps, spawner, translation_switch, None)
    }

    /// Creates a synchronous driver wired to a [`TranslationSwitch`] and optional
    /// [`SpeakerAttribution`] (SP-1..SP-9, RT-3).
    #[must_use]
    pub fn new_with_speaker(
        deps: PipelineDeps,
        spawner: Arc<S>,
        translation_switch: TranslationSwitch,
        speaker_attribution: Option<SpeakerAttribution>,
    ) -> Self {
        let shared_prices = SharedPriceTable::new(deps.config.prices.clone());
        Self::new_with_prices(
            deps,
            spawner,
            translation_switch,
            speaker_attribution,
            shared_prices,
        )
    }

    /// Creates a synchronous driver wired to a live [`SharedPriceTable`] (`price-plan` P-8).
    #[must_use]
    pub fn new_with_prices(
        deps: PipelineDeps,
        spawner: Arc<S>,
        translation_switch: TranslationSwitch,
        speaker_attribution: Option<SpeakerAttribution>,
        shared_prices: SharedPriceTable,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let translator = Arc::clone(&deps.translator);
        let reply_suggester = Arc::clone(&deps.reply_suggester);
        let note_taker = Arc::clone(&deps.note_taker);
        let vault_context = deps.vault_context.clone();
        let diarizer = diarizer_of(&deps);
        let mut engine = build_engine(
            deps,
            translation_switch,
            speaker_attribution,
            shared_prices,
            StopToken::new(),
        );
        engine.start();

        Self {
            engine,
            translator,
            reply_suggester,
            note_taker,
            vault_context,
            diarizer,
            spawner,
            tx,
            rx,
            shutdown_requested: false,
        }
    }

    /// Feeds one [`PipelineInput`] into the engine, dispatches spawned actions, and drains
    /// any inputs produced synchronously (e.g. when using [`InlineSpawner`]).
    pub fn send(&mut self, input: PipelineInput) {
        self.process_one(input);
        self.drain_inbox();
    }

    /// Convenience helper to feed a [`CaptionEvent`].
    pub fn send_caption(&mut self, event: CaptionEvent) {
        self.send(PipelineInput::Caption(event));
    }

    /// Convenience helper to feed a [`UiCommand`].
    pub fn send_command(&mut self, cmd: UiCommand) {
        self.send(PipelineInput::Ui(cmd));
    }

    /// Triggers one timer [`PipelineInput::Tick`].
    pub fn tick(&mut self) {
        self.send(PipelineInput::Tick);
    }

    /// Drains any pending results posted by workers into the engine inbox.
    pub fn drain_inbox(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.process_one(msg);
        }
    }

    /// Returns a read-only reference to the inner [`PipelineEngine`].
    #[must_use]
    pub fn engine(&self) -> &PipelineEngine {
        &self.engine
    }

    /// Shuts down the engine and flushes `usage.json`.
    pub fn shutdown(&mut self) {
        self.engine.shutdown();
    }

    fn process_one(&mut self, input: PipelineInput) {
        let actions = self.engine.handle(input);
        for action in actions {
            if dispatch_action(
                action,
                &self.tx,
                &self.translator,
                &self.reply_suggester,
                &self.note_taker,
                self.vault_context.as_ref(),
                self.diarizer.as_ref(),
                self.spawner.as_ref(),
            ) {
                self.shutdown_requested = true;
            }
        }
    }
}

/// Speaker embedder and saved profile store executing the M3 diarization actions.
type Diarizer = (Arc<dyn SpeakerEmbedder>, Arc<dyn SpeakerProfileStore>);

fn diarizer_of(deps: &PipelineDeps) -> Option<Diarizer> {
    deps.speaker_embedder
        .clone()
        .zip(deps.speaker_profiles.clone())
}

#[allow(clippy::too_many_arguments)]
fn dispatch_action(
    action: PipelineAction,
    tx: &Sender<PipelineInput>,
    translator: &Arc<dyn Translator>,
    reply_suggester: &Arc<dyn ReplySuggester>,
    note_taker: &Arc<dyn NoteTaker>,
    vault_context: Option<&Arc<dyn VaultContextSource>>,
    diarizer: Option<&Diarizer>,
    spawner: &dyn WorkerSpawner,
) -> bool {
    match action {
        PipelineAction::StartTranslate {
            job_id,
            kind,
            seq,
            attempt,
            request,
            cancel,
        } => {
            let translator = Arc::clone(translator);
            let tx = tx.clone();
            let lane = match kind {
                TranslateKind::Closed => WorkerKind::TranslateClosed,
                TranslateKind::Partial => WorkerKind::TranslatePartial,
            };
            spawner.spawn(
                lane,
                Box::new(move || {
                    let sentence_id = request.id;
                    let source_text = request.text.clone();
                    let outcome = translator.translate(&request, &cancel);
                    let _ = tx.send(PipelineInput::TranslateResult {
                        job_id,
                        sentence_id,
                        seq,
                        kind,
                        source_text,
                        attempt,
                        outcome,
                    });
                }),
            );
            false
        }
        PipelineAction::StartReply {
            job_id,
            request,
            target,
            cancel,
        } => {
            let reply_suggester = Arc::clone(reply_suggester);
            let tx = tx.clone();
            spawner.spawn(
                WorkerKind::Reply,
                Box::new(move || {
                    let delta_tx = tx.clone();
                    let mut on_delta = |full_text: &str| {
                        let _ = delta_tx.send(PipelineInput::ReplyDelta {
                            job_id,
                            text: full_text.to_string(),
                        });
                    };
                    let outcome = reply_suggester.suggest_with_backend(
                        &request,
                        &target,
                        &mut on_delta,
                        &cancel,
                    );
                    let _ = tx.send(PipelineInput::ReplyResult { job_id, outcome });
                }),
            );
            false
        }
        action @ (PipelineAction::StartKeynotes { .. }
        | PipelineAction::StartSummary { .. }
        | PipelineAction::StartBrief { .. }
        | PipelineAction::StartRangeSummary { .. }) => {
            dispatch_notes_action(action, tx, note_taker, spawner);
            false
        }
        PipelineAction::StartCompose {
            job_id,
            compose_id,
            attempt,
            request,
            cancel,
        } => {
            let translator = Arc::clone(translator);
            let tx = tx.clone();
            spawner.spawn_compose(Box::new(move || {
                let outcome = translator.compose(&request, &cancel);
                let _ = tx.send(PipelineInput::ComposeResult {
                    job_id,
                    compose_id,
                    attempt,
                    outcome,
                });
            }));
            false
        }
        PipelineAction::LoadOlderHistory {
            store,
            before,
            limit,
        } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let loaded = store.load_older_history(before, limit);
                let _ = tx.send(PipelineInput::OlderHistoryLoaded {
                    entries: loaded.entries,
                    reached_start: loaded.reached_start,
                });
            }));
            false
        }
        PipelineAction::LoadNoteLines {
            store,
            note_id,
            from,
            to,
        } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let result = store
                    .load_history_in_range(from, to)
                    .map_err(|err| err.to_string());
                let _ = tx.send(PipelineInput::NoteLinesLoaded { note_id, result });
            }));
            false
        }
        PipelineAction::SaveLive {
            store,
            saved_dir,
            from,
            to,
        } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let outcome = store.save_live_range_to(&saved_dir, from, to);
                let _ = tx.send(PipelineInput::SaveLiveFinished(outcome));
            }));
            false
        }
        PipelineAction::LoadRangeLines {
            job_id,
            store,
            from,
            to,
        } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let result = store
                    .load_history_in_range(from, to)
                    .map_err(|err| err.to_string());
                let _ = tx.send(PipelineInput::RangeLinesLoaded { job_id, result });
            }));
            false
        }
        PipelineAction::SaveRangeSummary {
            saved_dir,
            offset,
            summary,
        } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let outcome = rtt_store::save_range_summary_markdown(&saved_dir, &summary, offset);
                let _ = tx.send(PipelineInput::SaveLiveFinished(outcome));
            }));
            false
        }
        PipelineAction::LoadAnnotations { data_dir, from, to } => {
            let tx = tx.clone();
            spawner.spawn_io(Box::new(move || {
                let annotations = load_annotations_in_range(&data_dir, from, to);
                let _ = tx.send(PipelineInput::AnnotationsLoaded { annotations });
            }));
            false
        }
        PipelineAction::LoadVaultGlossary => {
            if let Some(source) = vault_context.cloned() {
                let tx = tx.clone();
                spawner.spawn_io(Box::new(move || {
                    let load = source.load_glossary();
                    let _ = tx.send(PipelineInput::VaultGlossaryLoaded {
                        entries: load.entries,
                        notice: load.notice,
                    });
                }));
            }
            false
        }
        PipelineAction::SearchVaultContext { generation, terms } => {
            if let Some(source) = vault_context.cloned() {
                let tx = tx.clone();
                spawner.spawn_io(Box::new(move || {
                    let background = source.search_background(&terms);
                    let _ = tx.send(PipelineInput::VaultContextLoaded {
                        generation,
                        background,
                    });
                }));
            }
            false
        }
        PipelineAction::WarmUpDiarizer => {
            if let Some((embedder, _)) = diarizer.cloned() {
                let tx = tx.clone();
                spawner.spawn_diarize(Box::new(move || {
                    let _ = tx.send(PipelineInput::DiarizerReady(embedder.warm_up()));
                }));
            }
            false
        }
        PipelineAction::EmbedSentence {
            id,
            generation,
            pcm,
        } => {
            if let Some((embedder, _)) = diarizer.cloned() {
                let tx = tx.clone();
                spawner.spawn_diarize(Box::new(move || match embedder.embed(&pcm) {
                    Ok(embedding) => {
                        let _ = tx.send(PipelineInput::SentenceEmbedded {
                            id,
                            generation,
                            embedding,
                        });
                    }
                    Err(err) => log::debug!("speaker embedding failed id={id}: {err}"),
                }));
            }
            false
        }
        PipelineAction::SaveSpeakerProfiles(profiles) => {
            if let Some((_, store)) = diarizer.cloned() {
                let tx = tx.clone();
                spawner.spawn_io(Box::new(move || {
                    if let Err(err) = store.save(&profiles) {
                        let _ = tx.send(PipelineInput::Notice(format!(
                            "Could not save speaker profiles: {err}"
                        )));
                    }
                }));
            }
            false
        }
        PipelineAction::Shutdown => true,
    }
}

fn dispatch_notes_action(
    action: PipelineAction,
    tx: &Sender<PipelineInput>,
    note_taker: &Arc<dyn NoteTaker>,
    spawner: &dyn WorkerSpawner,
) {
    match action {
        PipelineAction::StartKeynotes {
            job_id,
            note_id,
            batch_end_seq,
            last_line_at,
            request,
            cancel,
        } => {
            let note_taker = Arc::clone(note_taker);
            let tx = tx.clone();
            spawner.spawn(
                WorkerKind::Notes,
                Box::new(move || {
                    let outcome = note_taker.keynotes(&request, &cancel);
                    let _ = tx.send(PipelineInput::KeynotesResult {
                        job_id,
                        note_id,
                        batch_end_seq,
                        last_line_at,
                        outcome,
                    });
                }),
            );
        }
        PipelineAction::StartSummary {
            job_id,
            note_id,
            auto,
            title,
            request,
            cancel,
        } => {
            let note_taker = Arc::clone(note_taker);
            let tx = tx.clone();
            spawner.spawn(
                WorkerKind::Notes,
                Box::new(move || {
                    let delta_tx = tx.clone();
                    let delta_note_id = note_id.clone();
                    let mut on_delta = |full_text: &str| {
                        let _ = delta_tx.send(PipelineInput::SummaryDelta {
                            job_id,
                            note_id: delta_note_id.clone(),
                            text: full_text.to_string(),
                        });
                    };
                    let outcome = note_taker.summarize(&request, &mut on_delta, &cancel);
                    let _ = tx.send(PipelineInput::SummaryResult {
                        job_id,
                        note_id,
                        auto,
                        title,
                        outcome,
                    });
                }),
            );
        }
        PipelineAction::StartBrief {
            job_id,
            note_id,
            request,
        } => {
            let note_taker = Arc::clone(note_taker);
            let tx = tx.clone();
            spawner.spawn(
                WorkerKind::Notes,
                Box::new(move || {
                    let outcome = note_taker.brief(&request);
                    let _ = tx.send(PipelineInput::BriefResult {
                        job_id,
                        note_id,
                        outcome,
                    });
                }),
            );
        }
        PipelineAction::StartRangeSummary {
            job_id,
            request,
            cancel,
        } => {
            let note_taker = Arc::clone(note_taker);
            let tx = tx.clone();
            spawner.spawn(
                WorkerKind::Notes,
                Box::new(move || {
                    let delta_tx = tx.clone();
                    let mut on_delta = |full_text: &str| {
                        let _ = delta_tx.send(PipelineInput::RangeSummaryDelta {
                            job_id,
                            text: full_text.to_string(),
                        });
                    };
                    let outcome = note_taker.summarize(&request, &mut on_delta, &cancel);
                    let _ = tx.send(PipelineInput::RangeSummaryResult { job_id, outcome });
                }),
            );
        }
        PipelineAction::StartTranslate { .. }
        | PipelineAction::StartReply { .. }
        | PipelineAction::StartCompose { .. }
        | PipelineAction::LoadOlderHistory { .. }
        | PipelineAction::LoadNoteLines { .. }
        | PipelineAction::SaveLive { .. }
        | PipelineAction::LoadRangeLines { .. }
        | PipelineAction::SaveRangeSummary { .. }
        | PipelineAction::LoadAnnotations { .. }
        | PipelineAction::LoadVaultGlossary
        | PipelineAction::SearchVaultContext { .. }
        | PipelineAction::WarmUpDiarizer
        | PipelineAction::EmbedSentence { .. }
        | PipelineAction::SaveSpeakerProfiles(_)
        | PipelineAction::Shutdown => {}
    }
}

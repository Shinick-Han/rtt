//! Thread startup, `StopToken` propagation, and ordered shutdown assembly (T0.7).

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use rtt_core::{CaptionEvent, CaptionSource, StopToken, UiCommand, UiCommandSink, UiSink};

use crate::panic_guard::{spawn_guarded, GuardedThread, ThreadExit};

/// Input channels delivered to the pipeline worker thread.
pub struct PipelineInputs {
    /// Stream of caption events produced by the caption source thread.
    pub captions: Receiver<CaptionEvent>,
    /// Stream of user commands sent from the UI thread or global hotkey thread.
    pub commands: Receiver<UiCommand>,
}

/// Entrypoint closure for the single-threaded pipeline worker.
pub type PipelineTask = Box<dyn FnOnce(PipelineInputs, Arc<dyn UiSink>, StopToken) + Send>;

/// Exit summary returned when [`AppRuntime::shutdown`] finishes joining all worker threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Exit status of the captions source thread.
    pub captions: ThreadExit,
    /// Exit status of the pipeline thread.
    pub pipeline: ThreadExit,
}

/// Running RTT background worker runtime (captions thread + pipeline thread).
///
/// Startup order:
/// 1. Pipeline thread starts first so it is ready to consume events immediately.
/// 2. Captions thread starts second and pushes events into the pipeline channel.
///
/// Shutdown order:
/// 1. `StopToken::stop()` is triggered.
/// 2. Captions thread is joined first so its channel sender drops cleanly.
/// 3. Pipeline thread is joined second after observing shutdown and draining final work.
pub struct AppRuntime {
    stop: StopToken,
    command_tx: Option<Sender<UiCommand>>,
    captions_thread: GuardedThread,
    pipeline_thread: GuardedThread,
}

impl AppRuntime {
    /// Spawns the pipeline and captions threads wired together with shared `StopToken` and
    /// panic supervision, returning the running handle alongside the non-blocking [`UiCommandSink`].
    pub fn start(
        caption_source: Box<dyn CaptionSource>,
        pipeline_task: PipelineTask,
        ui_sink: Arc<dyn UiSink>,
    ) -> io::Result<(Self, UiCommandSink)> {
        let stop = StopToken::new();
        let (caption_tx, caption_rx) = mpsc::channel::<CaptionEvent>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();

        let pipeline_stop = stop.clone();
        let pipeline_ui = Arc::clone(&ui_sink);
        let pipeline_thread = spawn_guarded("pipeline", Arc::clone(&ui_sink), move || {
            let inputs = PipelineInputs {
                captions: caption_rx,
                commands: cmd_rx,
            };
            pipeline_task(inputs, pipeline_ui, pipeline_stop);
        })?;

        let captions_stop = stop.clone();
        let captions_thread = match spawn_guarded("captions", Arc::clone(&ui_sink), move || {
            let sink = Box::new(move |event: CaptionEvent| {
                let _ = caption_tx.send(event);
            });
            caption_source.run(sink, captions_stop);
        }) {
            Ok(thread) => thread,
            Err(err) => {
                stop.stop();
                drop(cmd_tx);
                let _ = pipeline_thread.join();
                return Err(err);
            }
        };

        let ui_cmd_tx = cmd_tx.clone();
        let ui_cmd_stop = stop.clone();
        let command_sink: UiCommandSink = Box::new(move |cmd: UiCommand| {
            if cmd == UiCommand::Quit {
                ui_cmd_stop.stop();
            }
            let _ = ui_cmd_tx.send(cmd);
        });

        let runtime = Self {
            stop,
            command_tx: Some(cmd_tx),
            captions_thread,
            pipeline_thread,
        };

        Ok((runtime, command_sink))
    }

    /// Returns a clone of the shared cooperative [`StopToken`].
    #[must_use]
    pub fn stop_token(&self) -> StopToken {
        self.stop.clone()
    }

    /// Requests stop and joins workers in deterministic order: captions first, then pipeline.
    #[must_use]
    pub fn shutdown(mut self) -> ShutdownReport {
        log::info!(target: "rtt_app::runtime", "shutdown requested");
        self.stop.stop();
        // Drop our copy of the command sender; the UI's command sink may also be dropped.
        self.command_tx.take();

        let captions = self.captions_thread.join();
        let pipeline = self.pipeline_thread.join();

        log::info!(
            target: "rtt_app::runtime",
            "shutdown complete (captions={:?}, pipeline={:?})",
            captions,
            pipeline
        );

        ShutdownReport { captions, pipeline }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rtt_core::{
        CancelToken, Config, EntryState, Lang, LlmError, LogEntry, Phase, SentenceId,
        SentenceUpdate, SourceStatus, Timestamp, TranslateRequest, Translator, UiUpdate,
    };
    use rtt_llm::KeySource;
    use rtt_testkit::{FakeTranslator, RecordingUiSink, ReplayMode, ReplayRecord, ReplaySource};

    use crate::startup::{build_llm_services, MISSING_KEY_NOTICE};

    use super::*;

    fn test_records() -> Vec<ReplayRecord> {
        vec![
            ReplayRecord {
                t_ms: 0,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
            ReplayRecord {
                t_ms: 10,
                event: CaptionEvent::Sentence(SentenceUpdate {
                    speech_window: None,
                    detected_lang: None,
                    translation: None,
                    native_translation: false,
                    speaker: None,
                    source_speaker: None,
                    audio_origin: None,
                    id: SentenceId(1),
                    text: "Well, that was fast.".to_string(),
                    phase: Phase::Closed,
                    at: Timestamp::from_millis(1_000),
                }),
            },
        ]
    }

    #[test]
    fn assembly_wires_replay_source_fake_translator_and_recording_ui_sink() {
        let source = Box::new(ReplaySource::new(test_records(), ReplayMode::Immediate));
        let translator = Arc::new(FakeTranslator::new());
        translator.push_ok("와, 빠르네.");
        let translator_worker = Arc::clone(&translator);
        let ui = Arc::new(RecordingUiSink::new());

        let pipeline: PipelineTask = Box::new(move |inputs, ui_sink, stop| {
            let cancel = CancelToken::new();
            while let Ok(event) = inputs.captions.recv() {
                if stop.is_stopped() {
                    break;
                }
                match event {
                    CaptionEvent::AudioBilled { .. } => {}
                    CaptionEvent::Status(status) => ui_sink.send(UiUpdate::Source(status)),
                    CaptionEvent::Sentence(update) => {
                        let req = TranslateRequest {
                            id: update.id,
                            text: update.text.clone(),
                            context: Vec::new(),
                            source: Some(Lang::En),
                            target: Lang::Ko,
                            prompt_context: None,
                        };
                        let translation = translator_worker
                            .translate(&req, &cancel)
                            .ok()
                            .map(|o| o.text);
                        ui_sink.send(UiUpdate::EntryUpsert(LogEntry {
                            id: update.id,
                            at: update.at,
                            source: update.text,
                            translation,
                            state: EntryState::Done,
                            speaker: None,
                            lang: None,
                            speaker_label: None,
                        }));
                    }
                }
            }
        });

        let (runtime, cmd_sink) =
            AppRuntime::start(source, pipeline, ui.clone()).expect("start runtime");

        // Wait briefly for immediate replay to finish, then quit cleanly.
        let deadline = Instant::now() + Duration::from_secs(2);
        while ui.entries().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        cmd_sink(UiCommand::Quit);
        drop(cmd_sink);

        let report = runtime.shutdown();
        assert_eq!(report.captions, ThreadExit::Completed);
        assert_eq!(report.pipeline, ThreadExit::Completed);
        assert_eq!(translator.call_count(), 1);

        let entries = ui.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, "Well, that was fast.");
        assert_eq!(entries[0].translation.as_deref(), Some("와, 빠르네."));
    }

    #[test]
    fn quit_command_propagates_stop_token_and_shuts_down_within_500ms() {
        let long_records = vec![
            ReplayRecord {
                t_ms: 0,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
            ReplayRecord {
                t_ms: 10_000,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
        ];
        let source = Box::new(ReplaySource::new(long_records, ReplayMode::Realtime));
        let ui = Arc::new(RecordingUiSink::new());

        let pipeline: PipelineTask = Box::new(move |inputs, ui_sink, stop| {
            while !stop.is_stopped() {
                match inputs.captions.recv_timeout(Duration::from_millis(20)) {
                    Ok(CaptionEvent::Status(st)) => ui_sink.send(UiUpdate::Source(st)),
                    Ok(CaptionEvent::Sentence(_) | CaptionEvent::AudioBilled { .. }) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        let (runtime, cmd_sink) =
            AppRuntime::start(source, pipeline, ui.clone()).expect("start runtime");

        let deadline = Instant::now() + Duration::from_secs(1);
        while ui.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        let stop_started = Instant::now();
        cmd_sink(UiCommand::Quit);
        drop(cmd_sink);
        assert!(runtime.stop_token().is_stopped());

        let report = runtime.shutdown();
        let elapsed = stop_started.elapsed();
        assert_eq!(report.captions, ThreadExit::Completed);
        assert_eq!(report.pipeline, ThreadExit::Completed);
        assert!(
            elapsed < Duration::from_millis(500),
            "expected shutdown within 500ms, got {elapsed:?}"
        );
    }

    #[test]
    fn pipeline_panic_is_converted_to_notice_and_shutdown_completes() {
        let source = Box::new(ReplaySource::new(test_records(), ReplayMode::Immediate));
        let ui = Arc::new(RecordingUiSink::new());

        let pipeline: PipelineTask = Box::new(move |_inputs, _ui_sink, _stop| {
            panic!("simulated pipeline panic");
        });

        let (runtime, cmd_sink) =
            AppRuntime::start(source, pipeline, ui.clone()).expect("start runtime");
        drop(cmd_sink);

        let report = runtime.shutdown();
        assert_eq!(report.captions, ThreadExit::Completed);
        assert_eq!(
            report.pipeline,
            ThreadExit::Panicked("simulated pipeline panic".to_string())
        );

        let notices = ui.notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("pipeline"));
        assert!(notices[0].contains("simulated pipeline panic"));
    }

    #[test]
    fn missing_key_keeps_caption_recording_alive_while_disabling_translation() {
        let source = Box::new(ReplaySource::new(test_records(), ReplayMode::Immediate));
        let ui = Arc::new(RecordingUiSink::new());
        let llm = build_llm_services(&Config::default(), KeySource::Missing, ui.as_ref());
        assert!(!llm.has_key);

        let pipeline: PipelineTask = Box::new(move |inputs, ui_sink, _stop| {
            let cancel = CancelToken::new();
            while let Ok(event) = inputs.captions.recv() {
                if let CaptionEvent::Sentence(update) = event {
                    let translation = if llm.has_key {
                        llm.translator
                            .translate(
                                &TranslateRequest {
                                    id: update.id,
                                    text: update.text.clone(),
                                    context: Vec::new(),
                                    source: Some(Lang::En),
                                    target: Lang::Ko,
                                    prompt_context: None,
                                },
                                &cancel,
                            )
                            .ok()
                            .map(|o| o.text)
                    } else {
                        // Confirm calling the disabled service returns MissingKey without network I/O.
                        let err = llm
                            .translator
                            .translate(
                                &TranslateRequest {
                                    id: update.id,
                                    text: update.text.clone(),
                                    context: Vec::new(),
                                    source: Some(Lang::En),
                                    target: Lang::Ko,
                                    prompt_context: None,
                                },
                                &cancel,
                            )
                            .err();
                        debug_assert_eq!(err, Some(LlmError::MissingKey));
                        None
                    };

                    ui_sink.send(UiUpdate::EntryUpsert(LogEntry {
                        id: update.id,
                        at: update.at,
                        source: update.text,
                        translation,
                        state: EntryState::Open,
                        speaker: None,
                        lang: None,
                        speaker_label: None,
                    }));
                }
            }
        });

        let (runtime, cmd_sink) =
            AppRuntime::start(source, pipeline, ui.clone()).expect("start runtime");

        let deadline = Instant::now() + Duration::from_secs(2);
        while ui.entries().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        cmd_sink(UiCommand::Quit);
        drop(cmd_sink);
        let report = runtime.shutdown();
        assert_eq!(report.captions, ThreadExit::Completed);
        assert_eq!(report.pipeline, ThreadExit::Completed);

        assert_eq!(ui.notices(), vec![MISSING_KEY_NOTICE.to_string()]);
        let entries = ui.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, "Well, that was fast.");
        assert_eq!(entries[0].translation, None);
    }
}

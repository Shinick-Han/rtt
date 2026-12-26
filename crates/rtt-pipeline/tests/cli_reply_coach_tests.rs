//! Request-time coach selection, cancellation and API accounting.
use std::sync::Arc;

use rtt_core::{
    CancelToken, CaptionEvent, CliAgentKind, CliToolMode, Config, LlmAvailability, LlmError, Phase,
    ReplyBackend, ReplyOutput, ReplyRequest, ReplyState, ReplySuggester, SentenceId,
    SentenceUpdate, SharedReplyBackend, StopToken, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    ManualSpawner, PipelineAction, PipelineDeps, PipelineDriver, PipelineEngine, PipelineInput,
    WorkerKind, MISSING_KEY_REPLY_MESSAGE,
};
use rtt_store::{DataStore, UtcOffset};
use rtt_testkit::{FakeTranslator, ManualClock, RecordingUiSink};

struct Availability(bool, SharedReplyBackend);

impl LlmAvailability for Availability {
    fn available(&self) -> bool {
        self.0
    }
    fn active_reply_backend(&self) -> ReplyBackend {
        self.1.get()
    }
}

fn cli(id: &str) -> ReplyBackend {
    ReplyBackend::CliSession {
        agent: CliAgentKind::Claude,
        session_id: id.into(),
        session_path: None,
        cwd: None,
        label: "test".into(),
        tool_mode: CliToolMode::NoTools,
    }
}

fn caption() -> CaptionEvent {
    CaptionEvent::Sentence(SentenceUpdate {
        id: SentenceId(1),
        text: "Any news?".into(),
        phase: Phase::Open,
        at: Timestamp(1000),
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
    })
}

fn setup(
    key: bool,
    target: ReplyBackend,
) -> (
    PipelineEngine,
    SharedReplyBackend,
    Arc<RecordingUiSink>,
    Arc<ManualClock>,
) {
    let backend = SharedReplyBackend::new(target);
    let ui = Arc::new(RecordingUiSink::new());
    let clock = Arc::new(ManualClock::from_millis(1000));
    let mut engine = PipelineEngine::new(
        Config::default(),
        clock.clone(),
        ui.clone(),
        None,
        UtcOffset::UTC,
        key,
        vec![],
    )
    .with_llm_available(Arc::new(Availability(key, backend.clone())));
    engine.handle(PipelineInput::Caption(caption()));
    (engine, backend, ui, clock)
}

fn request(engine: &mut PipelineEngine) -> (u64, ReplyBackend, CancelToken) {
    let actions = engine.handle(PipelineInput::Ui(UiCommand::RequestReply));
    let [PipelineAction::StartReply {
        job_id,
        target,
        cancel,
        request,
    }] = actions.as_slice()
    else {
        panic!("expected a single reply");
    };
    assert_eq!(request.lines, ["Any news?"]);
    (*job_id, target.clone(), cancel.clone())
}

fn done(engine: &mut PipelineEngine, job_id: u64, usage: Usage) {
    engine.handle(PipelineInput::ReplyResult {
        job_id,
        outcome: Ok(ReplyOutput {
            raw: "Good news.".into(),
            parsed: None,
            usage,
        }),
    });
}

fn expect_no_key(engine: &mut PipelineEngine, ui: &RecordingUiSink) {
    ui.clear();
    assert!(engine
        .handle(PipelineInput::Ui(UiCommand::RequestReply))
        .is_empty());
    assert!(
        matches!(ui.updates().last(), Some(UiUpdate::Reply(ReplyState::Failed { message })) if message == MISSING_KEY_REPLY_MESSAGE)
    );
}

#[test]
fn cli_works_without_key_then_api_requires_one() {
    let (mut engine, backend, ui, _) = setup(false, cli("first"));
    assert!(ui
        .notices()
        .iter()
        .any(|m| m.contains("CLI reply suggestions are available")));
    let (id, target, _) = request(&mut engine);
    backend.set(cli("second"));
    assert_eq!(target, cli("first"));
    assert!(engine
        .handle(PipelineInput::Ui(UiCommand::RequestReply))
        .is_empty());
    done(&mut engine, id, Usage::default());
    assert!(matches!(
        ui.updates().last(),
        Some(UiUpdate::Reply(ReplyState::Done(_)))
    ));
    assert_eq!(request(&mut engine).1, cli("second"));
    engine.handle(PipelineInput::Ui(UiCommand::CancelReply));
    backend.set(ReplyBackend::Api);
    expect_no_key(&mut engine, &ui);
}

#[test]
fn cli_does_not_clear_missing_key_latch_while_probe_still_reports_available() {
    let (mut engine, backend, ui, _) = setup(true, ReplyBackend::Api);
    let (id, _, _) = request(&mut engine);
    engine.handle(PipelineInput::ReplyResult {
        job_id: id,
        outcome: Err(LlmError::MissingKey),
    });
    backend.set(cli("local"));
    let (id, _, _) = request(&mut engine);
    done(&mut engine, id, Usage::default());
    backend.set(ReplyBackend::Api);
    expect_no_key(&mut engine, &ui);
}

#[test]
fn cost_uses_original_backend_and_cli_rolls_over_without_marking_unknown() {
    let (mut engine, backend, ui, clock) = setup(true, ReplyBackend::Api);
    let (id, _, _) = request(&mut engine);
    backend.set(cli("first"));
    done(
        &mut engine,
        id,
        Usage {
            model: Config::default().reply_model,
            input_tokens: 1000,
            ..Usage::default()
        },
    );
    let cost = engine.cost_meter().session_usd();
    assert!(cost > 0.0);
    let (id, _, _) = request(&mut engine);
    backend.set(ReplyBackend::Api);
    done(&mut engine, id, Usage::default());
    engine.handle(PipelineInput::Tick);
    assert!(ui
        .updates()
        .iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(
                !s.unpriced_model_seen
                    && s.session_usd == cost
                    && s.today_usd == cost
                    && s.input_tokens == 1000
            ),
            _ => None,
        })
        .unwrap());
    backend.set(cli("next"));
    let (id, _, _) = request(&mut engine);
    clock.advance_ms(86_400_000);
    done(&mut engine, id, Usage::default());
    assert_eq!(engine.cost_meter().session_usd(), cost);
    assert_eq!(engine.cost_meter().today_usd(), 0.0);
}

#[test]
fn cancel_returns_idle_and_late_result_cannot_finish_next_job() {
    let (mut engine, _, ui, _) = setup(false, cli("active"));
    let (old, _, token) = request(&mut engine);
    ui.clear();
    engine.handle(PipelineInput::Ui(UiCommand::CancelReply));
    engine.handle(PipelineInput::Ui(UiCommand::CancelReply));
    assert!(token.is_cancelled());
    assert!(matches!(
        ui.updates().as_slice(),
        [UiUpdate::Reply(ReplyState::Idle)]
    ));
    let (new, _, next) = request(&mut engine);
    ui.clear();
    engine.handle(PipelineInput::ReplyDelta {
        job_id: old,
        text: "late".into(),
    });
    done(&mut engine, old, Usage::default());
    assert!(ui.is_empty());
    assert!(!next.is_cancelled());
    done(&mut engine, new, Usage::default());
    assert!(matches!(
        ui.updates().last(),
        Some(UiUpdate::Reply(ReplyState::Done(_)))
    ));
}

struct Worker;

impl ReplySuggester for Worker {
    fn suggest(
        &self,
        _: &ReplyRequest,
        _: &mut dyn FnMut(&str),
        _: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        panic!("worker must use suggest_with_backend")
    }
    fn suggest_with_backend(
        &self,
        _: &ReplyRequest,
        target: &ReplyBackend,
        _: &mut dyn FnMut(&str),
        _: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        assert_eq!(target, &cli("local"));
        Ok(ReplyOutput {
            raw: "Good news.".into(),
            parsed: None,
            usage: Usage::default(),
        })
    }
}

#[test]
fn runtime_worker_receives_snapshotted_target() {
    let backend = SharedReplyBackend::new(cli("local"));
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let mut deps = PipelineDeps::production(
        Config::default(),
        DataStore::new(std::env::temp_dir(), "unused"),
        Arc::new(FakeTranslator::new()),
        Arc::new(Worker),
        ui.clone(),
        StopToken::new(),
    )
    .with_llm_available(Arc::new(Availability(false, backend.clone())));
    deps.store = None;
    let mut pipeline = PipelineDriver::new(deps, spawner.clone());
    pipeline.send_caption(caption());
    pipeline.send_command(UiCommand::RequestReply);
    backend.set(ReplyBackend::Api);
    assert!(spawner.run_next_of(WorkerKind::Reply));
    pipeline.drain_inbox();
    assert!(matches!(
        ui.updates().last(),
        Some(UiUpdate::Reply(ReplyState::Done(_)))
    ));
    pipeline.shutdown();
}

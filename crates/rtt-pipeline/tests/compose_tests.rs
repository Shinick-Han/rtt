//! Integration tests for Say compose translation in `rtt-pipeline` (`say-plan` 3.2, 3.3, 6).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, Clock, ComposeId, ComposeState, Config, FixedAvailability, FixedLanguages, Lang,
    LanguageSettings, LlmAvailability, LlmError, NoteEvent, NoteSink, NotesExport, NotesSettings,
    Phase, Price, PriceTable, SentenceId, SentenceUpdate, SharedNotesSettings, StopToken,
    Timestamp, TranslateOutput, UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    resolve_compose_languages, InlineSpawner, ManualSpawner, PipelineAction, PipelineDeps,
    PipelineDriver, PipelineEngine, PipelineInput, WorkerKind,
    COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE, MISSING_KEY_NOTICE, MISSING_KEY_REPLY_MESSAGE,
};
use rtt_store::{load_recent_history, load_usage, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-compose-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct ToggleAvailability(AtomicBool);

impl ToggleAvailability {
    fn new(initial: bool) -> Self {
        Self(AtomicBool::new(initial))
    }

    fn set(&self, available: bool) {
        self.0.store(available, Ordering::Release);
    }
}

impl LlmAvailability for ToggleAvailability {
    fn available(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct RecordingNoteSink {
    events: Mutex<Vec<String>>,
}

impl RecordingNoteSink {
    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

impl NoteSink for RecordingNoteSink {
    fn send(&self, event: NoteEvent) {
        self.events.lock().unwrap().push(format!("{event:?}"));
    }
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

fn base_ts() -> Timestamp {
    Timestamp::from_millis(1_795_521_600_000)
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator,
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    }
}

#[test]
fn say_compose_roundtrip_translating_to_done_with_last_4_context_lines() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_compose_ok("Give me two minutes, I'll be right back.");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    )
    .with_languages(Arc::new(FixedLanguages(LanguageSettings {
        heard: Some(Lang::En),
        target: Lang::Ko,
    })));
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    for i in 1..=6u64 {
        driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(i),
            text: format!("Caption line {i}."),
            phase: Phase::Closed,
            at: clock.now(),
        }));
    }
    while spawner.run_next_of(WorkerKind::TranslateClosed) {
        driver.drain_inbox();
    }

    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "  2분만 줘, 금방 올게  ".to_string(),
    });

    assert_eq!(
        ui.compose_updates(),
        vec![(ComposeId(1), ComposeState::Translating)]
    );
    assert_eq!(spawner.pending_compose_count(), 1);

    assert!(spawner.run_next_compose());
    driver.drain_inbox();

    assert_eq!(
        ui.compose_updates(),
        vec![
            (ComposeId(1), ComposeState::Translating),
            (
                ComposeId(1),
                ComposeState::Done {
                    text: "Give me two minutes, I'll be right back.".to_string(),
                    target: Lang::En,
                }
            ),
        ]
    );

    let recorded = translator.compose_requests();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].text, "2분만 줘, 금방 올게");
    assert_eq!(recorded[0].source, Lang::Ko);
    assert_eq!(recorded[0].target, Lang::En);
    assert_eq!(
        recorded[0].context,
        vec![
            "Caption line 3.".to_string(),
            "Caption line 4.".to_string(),
            "Caption line 5.".to_string(),
            "Caption line 6.".to_string(),
        ]
    );
}

#[test]
fn say_compose_missing_key_emits_notice_and_failed_without_calling_translator() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let avail = Arc::new(ToggleAvailability::new(false));
    let spawner = Arc::new(InlineSpawner);

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    )
    .with_llm_available(avail.clone());
    let mut driver = PipelineDriver::new(deps, spawner);

    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "안녕".to_string(),
    });

    assert_eq!(translator.compose_call_count(), 0);
    assert_eq!(ui.notices(), vec![MISSING_KEY_NOTICE.to_string()]);
    assert_eq!(
        ui.compose_updates(),
        vec![(
            ComposeId(1),
            ComposeState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            }
        )]
    );

    // Once a key is added, Compose succeeds without restarting.
    avail.set(true);
    translator.push_compose_ok("Hi there.");
    driver.send_command(UiCommand::Compose {
        id: ComposeId(2),
        text: "안녕".to_string(),
    });
    assert_eq!(translator.compose_call_count(), 1);
    assert_eq!(
        ui.compose_updates().last(),
        Some(&(
            ComposeId(2),
            ComposeState::Done {
                text: "Hi there.".to_string(),
                target: Lang::En,
            }
        ))
    );
}

#[test]
fn say_compose_budget_limit_fails_with_translation_budget_message_and_resumes_after_5m() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(InlineSpawner);

    let mut prices = PriceTable::new();
    prices.insert(
        "expensive-model",
        Price {
            input: 1_000_000.0,
            cached_input: 0.0,
            output: 0.0,
        },
    );

    let cfg = Config {
        partial_translation: false,
        history_enabled: false,
        max_hourly_usd: Some(1.0),
        prices,
        ..Config::default()
    };

    // First compose call spends $0.05 in 30s -> hourly = $6.00 > $1.00 limit.
    translator.push_compose_action(rtt_testkit::FakeTranslateAction::ok_with_output(
        TranslateOutput {
            text: "First one.".to_string(),
            usage: Usage {
                model: "expensive-model".to_string(),
                input_tokens: 50,
                cached_input_tokens: 0,
                output_tokens: 0,
            },
            latency_ms: 5,
        },
    ));

    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, spawner);

    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "첫 번째".to_string(),
    });
    assert_eq!(translator.compose_call_count(), 1);
    let budget_notice = ui
        .notices()
        .into_iter()
        .find(|n| n.contains("exceeded limit"))
        .expect("budget guard notice emitted");

    // Second compose while budget guard is active fails immediately with the same message.
    driver.send_command(UiCommand::Compose {
        id: ComposeId(2),
        text: "두 번째".to_string(),
    });
    assert_eq!(translator.compose_call_count(), 1);
    assert_eq!(
        ui.compose_updates().last(),
        Some(&(
            ComposeId(2),
            ComposeState::Failed {
                message: budget_notice.clone(),
            }
        ))
    );

    // After 5m + 1s the 5-minute window clears (hourly = 0 <= 1.0), so Compose works again.
    clock.advance_ms(5 * 60 * 1_000 + 1_000);
    driver.send_command(UiCommand::Compose {
        id: ComposeId(3),
        text: "세 번째".to_string(),
    });
    assert_eq!(translator.compose_call_count(), 2);
    assert!(matches!(
        ui.compose_updates().last(),
        Some((ComposeId(3), ComposeState::Done { .. }))
    ));
}

#[test]
fn say_compose_retries_once_after_failure_and_respects_rate_limit_cap() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_compose_err(LlmError::Timeout);
    translator.push_compose_ok("Recovered on retry.");
    translator.push_compose_err(LlmError::RateLimited {
        retry_after_ms: Some(20_000),
    });
    translator.push_compose_err(LlmError::Network("still down".to_string()));

    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Case 1: Timeout -> retry at +500ms -> Done.
    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "재시도 성공".to_string(),
    });
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(
        ui.compose_updates(),
        vec![(ComposeId(1), ComposeState::Translating)]
    );

    clock.advance_ms(499);
    driver.tick();
    assert_eq!(spawner.pending_compose_count(), 0);

    clock.advance_ms(1);
    driver.tick();
    assert_eq!(spawner.pending_compose_count(), 1);
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(
        ui.compose_updates().last(),
        Some(&(
            ComposeId(1),
            ComposeState::Done {
                text: "Recovered on retry.".to_string(),
                target: Lang::En,
            }
        ))
    );

    // Case 2: RateLimited(20s) capped at 10s -> retry also fails -> Failed.
    driver.send_command(UiCommand::Compose {
        id: ComposeId(2),
        text: "재시도 실패".to_string(),
    });
    assert!(spawner.run_next_compose());
    driver.drain_inbox();

    clock.advance_ms(9_999);
    driver.tick();
    assert_eq!(spawner.pending_compose_count(), 0);

    clock.advance_ms(1);
    driver.tick();
    assert_eq!(spawner.pending_compose_count(), 1);
    assert!(spawner.run_next_compose());
    driver.drain_inbox();

    assert_eq!(
        ui.compose_updates().last(),
        Some(&(
            ComposeId(2),
            ComposeState::Failed {
                message: "network error: still down".to_string(),
            }
        ))
    );
    assert_eq!(driver.engine().cost_meter().errors(), 3);
}

#[test]
fn say_compose_limits_concurrency_to_two_and_queues_additional_requests_fifo() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_compose_ok("one");
    translator.push_compose_ok("two");
    translator.push_compose_ok("three");
    translator.push_compose_ok("four");

    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        clock,
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    for i in 1..=4u64 {
        driver.send_command(UiCommand::Compose {
            id: ComposeId(i),
            text: format!("문장 {i}"),
        });
    }

    // All 4 emitted Translating immediately, but only 2 are dispatched in flight.
    assert_eq!(ui.compose_updates().len(), 4);
    assert_eq!(driver.engine().in_flight_compose_count(), 2);
    assert_eq!(driver.engine().queued_compose_count(), 2);
    assert_eq!(spawner.pending_compose_count(), 2);

    // Finish #1 -> #3 dispatches immediately.
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(driver.engine().in_flight_compose_count(), 2);
    assert_eq!(driver.engine().queued_compose_count(), 1);
    assert_eq!(spawner.pending_compose_count(), 2);

    // Finish #2 -> #4 dispatches immediately.
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(driver.engine().in_flight_compose_count(), 2);
    assert_eq!(driver.engine().queued_compose_count(), 0);

    // Finish #3 and #4.
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(driver.engine().in_flight_compose_count(), 0);

    let done_ids: Vec<(ComposeId, String)> = ui
        .compose_updates()
        .into_iter()
        .filter_map(|(id, state)| match state {
            ComposeState::Done { text, .. } => Some((id, text)),
            _ => None,
        })
        .collect();
    assert_eq!(
        done_ids,
        vec![
            (ComposeId(1), "one".to_string()),
            (ComposeId(2), "two".to_string()),
            (ComposeId(3), "three".to_string()),
            (ComposeId(4), "four".to_string()),
        ]
    );
}

#[test]
fn say_compose_is_dispatched_ahead_of_caption_translations() {
    // Part A: Queued compose takes priority over newly arriving closed captions.
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    for i in 1..=3u64 {
        driver.send_command(UiCommand::Compose {
            id: ComposeId(i),
            text: format!("할 말 {i}"),
        });
    }
    assert_eq!(spawner.pending_compose_count(), 2);
    assert_eq!(driver.engine().queued_compose_count(), 1);

    // Closed caption arrives while compose #3 is waiting in the compose queue.
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Incoming closed caption.".to_string(),
        phase: Phase::Closed,
        at: clock.now(),
    }));
    // Caption translation must NOT jump ahead of waiting compose #3.
    assert_eq!(spawner.pending_count_of(WorkerKind::TranslateClosed), 0);
    assert_eq!(driver.engine().queued_closed_count(), 1);

    // Complete compose #1 -> compose #3 is queued FIRST, then closed caption is dispatched.
    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert_eq!(driver.engine().queued_compose_count(), 0);
    assert_eq!(spawner.pending_compose_count(), 2); // compose #2 + compose #3
    assert_eq!(spawner.pending_count_of(WorkerKind::TranslateClosed), 1);

    // Drain remaining tasks cleanly.
    while spawner.run_next() {
        driver.drain_inbox();
    }
    assert_eq!(translator.compose_call_count(), 3);
    assert_eq!(translator.call_count(), 1);

    // Part B: Direct engine action ordering when both a compose retry and closed retry are ready on the same tick.
    let engine_clock = Arc::new(ManualClock::new(base_ts()));
    let mut engine = PipelineEngine::new(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        engine_clock.clone(),
        Arc::new(RecordingUiSink::new()),
        None,
        kst(),
        true,
        Vec::new(),
    );
    engine.start();

    let closed_actions = engine.handle(PipelineInput::Caption(CaptionEvent::Sentence(
        SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(1),
            text: "Caption retry me.".to_string(),
            phase: Phase::Closed,
            at: engine_clock.now(),
        },
    )));
    let (closed_job, closed_seq) = closed_actions
        .iter()
        .find_map(|a| match a {
            PipelineAction::StartTranslate { job_id, seq, .. } => Some((*job_id, *seq)),
            _ => None,
        })
        .expect("closed started");

    let compose_actions = engine.handle(PipelineInput::Ui(UiCommand::Compose {
        id: ComposeId(9),
        text: "재시도 우선".to_string(),
    }));
    let compose_job = compose_actions
        .iter()
        .find_map(|a| match a {
            PipelineAction::StartCompose { job_id, .. } => Some(*job_id),
            _ => None,
        })
        .expect("compose started");

    // Fail both at the exact same timestamp so both retries become ready at +500ms.
    let _ = engine.handle(PipelineInput::TranslateResult {
        job_id: closed_job,
        sentence_id: SentenceId(1),
        seq: closed_seq,
        kind: rtt_pipeline::TranslateKind::Closed,
        source_text: "Caption retry me.".to_string(),
        attempt: 0,
        outcome: Err(LlmError::Timeout),
    });
    let _ = engine.handle(PipelineInput::ComposeResult {
        job_id: compose_job,
        compose_id: ComposeId(9),
        attempt: 0,
        outcome: Err(LlmError::Timeout),
    });

    engine_clock.advance_ms(500);
    let tick_actions = engine.handle(PipelineInput::Tick);
    assert_eq!(tick_actions.len(), 2);
    assert!(matches!(
        tick_actions[0],
        PipelineAction::StartCompose {
            compose_id: ComposeId(9),
            attempt: 1,
            ..
        }
    ));
    assert!(matches!(
        tick_actions[1],
        PipelineAction::StartTranslate { attempt: 1, .. }
    ));
}

#[test]
fn say_compose_increments_cost_stats_and_usage_json_without_writing_history_or_notes() {
    let tmp = TempDir::new("cost_and_isolation");
    let store = DataStore::with_offset(tmp.path(), "say-session-1", kst());
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    translator.push_compose_action(rtt_testkit::FakeTranslateAction::ok_with_output(
        TranslateOutput {
            text: "On my way.".to_string(),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 1_000,
                cached_input_tokens: 0,
                output_tokens: 500,
            },
            latency_ms: 12,
        },
    ));
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let spawner = Arc::new(InlineSpawner);

    let deps = make_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        Some(store),
    )
    .with_note_sink(Arc::clone(&note_sink) as Arc<dyn NoteSink>);
    let mut driver = PipelineDriver::new(deps, spawner);

    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "지금 가고 있어".to_string(),
    });
    clock.advance_ms(1_000);
    driver.tick();
    driver.shutdown();

    // StatsSnapshot updated with tokens, call count, and USD cost.
    let stats = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("stats snapshot emitted");
    assert_eq!(stats.input_tokens, 1_000);
    assert_eq!(stats.output_tokens, 500);
    assert_eq!(stats.translate_calls, 1);
    assert!(stats.session_usd > 0.0);
    assert!(stats.today_usd > 0.0);

    // usage.json persisted the cost.
    let usage = load_usage(tmp.path());
    let total_saved_usd: f64 = usage.days.values().sum();
    assert!(total_saved_usd > 0.0);

    // History, UI caption entries, and Notes received ZERO Say content.
    let history = load_recent_history(tmp.path(), 50);
    assert!(history.entries.is_empty());
    assert!(ui.entries().is_empty());
    assert!(note_sink.events().is_empty());
}

#[test]
fn say_compose_language_table_covers_all_cases() {
    let cases = [
        (
            LanguageSettings {
                heard: Some(Lang::En),
                target: Lang::Ko,
            },
            Ok((Lang::Ko, Lang::En)),
        ),
        (
            LanguageSettings {
                heard: Some(Lang::Ja),
                target: Lang::Ko,
            },
            Ok((Lang::Ko, Lang::Ja)),
        ),
        (
            LanguageSettings {
                heard: Some(Lang::Ko),
                target: Lang::Ko,
            },
            Ok((Lang::Ko, Lang::En)),
        ),
        (
            LanguageSettings {
                heard: None,
                target: Lang::Ko,
            },
            Ok((Lang::Ko, Lang::En)),
        ),
        (
            LanguageSettings {
                heard: Some(Lang::Ja),
                target: Lang::En,
            },
            Ok((Lang::En, Lang::Ja)),
        ),
        (
            LanguageSettings {
                heard: Some(Lang::En),
                target: Lang::En,
            },
            Err(COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE),
        ),
        (
            LanguageSettings {
                heard: None,
                target: Lang::En,
            },
            Err(COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE),
        ),
    ];

    for (idx, (langs, expected)) in cases.into_iter().enumerate() {
        assert_eq!(
            resolve_compose_languages(langs),
            expected,
            "pure table mismatch at case {idx} ({langs:?})"
        );

        let clock = ManualClock::new(base_ts());
        let translator = Arc::new(FakeTranslator::new());
        let ui = Arc::new(RecordingUiSink::new());
        let deps = make_deps(
            Config {
                history_enabled: false,
                ..Config::default()
            },
            clock,
            Arc::clone(&translator),
            Arc::clone(&ui),
            None,
        )
        .with_languages(Arc::new(FixedLanguages(langs)));
        let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
        driver.send_command(UiCommand::Compose {
            id: ComposeId(1),
            text: "test phrase".to_string(),
        });

        match expected {
            Ok((src, dst)) => {
                let reqs = translator.compose_requests();
                assert_eq!(reqs.len(), 1, "case {idx} should send compose request");
                assert_eq!((reqs[0].source, reqs[0].target), (src, dst));
                assert_eq!(
                    ui.compose_updates(),
                    vec![
                        (ComposeId(1), ComposeState::Translating),
                        (
                            ComposeId(1),
                            ComposeState::Done {
                                text: format!("[{}] test phrase", dst.code()),
                                target: dst,
                            }
                        ),
                    ]
                );
            }
            Err(msg) => {
                assert_eq!(
                    translator.compose_call_count(),
                    0,
                    "case {idx} must not send compose request"
                );
                assert_eq!(
                    ui.compose_updates(),
                    vec![(
                        ComposeId(1),
                        ComposeState::Failed {
                            message: msg.to_string(),
                        }
                    )]
                );
            }
        }
    }
}

#[test]
fn say_compose_clear_live_preserves_inflight_compose_and_resets_future_context() {
    let clock = ManualClock::new(base_ts());
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: false,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Old topic.".to_string(),
        phase: Phase::Closed,
        at: clock.now(),
    }));
    while spawner.run_next_of(WorkerKind::TranslateClosed) {
        driver.drain_inbox();
    }

    driver.send_command(UiCommand::Compose {
        id: ComposeId(1),
        text: "첫 문장".to_string(),
    });
    // ClearLive arrives while ComposeId(1) is still in flight.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });

    assert!(spawner.run_next_compose());
    driver.drain_inbox();
    assert!(matches!(
        ui.compose_updates().last(),
        Some((ComposeId(1), ComposeState::Done { .. }))
    ));

    // New compose after ClearLive should not receive pre-clear captions as context.
    driver.send_command(UiCommand::Compose {
        id: ComposeId(2),
        text: "새 문장".to_string(),
    });
    assert!(spawner.run_next_compose());
    driver.drain_inbox();

    let reqs = translator.compose_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].context, vec!["Old topic.".to_string()]);
    assert!(reqs[1].context.is_empty());
}

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    CancelToken, CaptionEvent, CaptionSource, Config, ContextPair, EntryState, LlmError, LogEntry,
    Phase, Price, PriceTable, ReplyOutput, ReplyRequest, ReplyState, ReplySuggester, SentenceId,
    SentenceUpdate, SharedPriceTable, SourceStatus, StopToken, Timestamp, TranslateOutput,
    UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    spawn_pipeline, InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, WorkerKind,
    NO_CAPTIONS_MESSAGE,
};
use rtt_store::{
    add_day_cost, load_config, load_recent_history, load_usage, parse_rfc3339_timestamp, DataStore,
    UtcOffset,
};
use rtt_testkit::{
    FakeReplyAction, FakeReplySuggester, FakeTranslateAction, FakeTranslator, ManualClock,
    RecordingUiSink, ReplayMode, ReplayRecord, ReplaySource,
};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-test-{prefix}-{}-{seq}",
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

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

fn sentence_rec(t_ms: u64, base: Timestamp, id: u64, text: &str, phase: Phase) -> ReplayRecord {
    ReplayRecord {
        t_ms,
        event: CaptionEvent::Sentence(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: SentenceId(id),
            text: text.to_string(),
            phase,
            at: base.add_ms(t_ms as i64),
        }),
    }
}

fn ready_rec(t_ms: u64) -> ReplayRecord {
    ReplayRecord {
        t_ms,
        event: CaptionEvent::Status(SourceStatus::Ready),
    }
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator,
        reply_suggester: reply,
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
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

fn replay_into_driver<S: rtt_pipeline::WorkerSpawner + 'static>(
    driver: Arc<Mutex<PipelineDriver<S>>>,
    records: Vec<ReplayRecord>,
    clock: ManualClock,
    base: Timestamp,
) {
    let source =
        Box::new(ReplaySource::new(records, ReplayMode::Immediate).with_manual_clock(clock, base));
    let d = Arc::clone(&driver);
    source.run(
        Box::new(move |ev| {
            d.lock().expect("lock driver").send_caption(ev);
        }),
        StopToken::new(),
    );
}

fn final_entries_by_id(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for entry in ui.entries() {
        map.insert(entry.id, entry);
    }
    map
}

#[test]
fn p1_closed_sentences_translated_serially_in_order() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        reply,
        Arc::clone(&ui),
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(deps, Arc::clone(&spawner))));

    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "First sentence.", Phase::Closed),
        sentence_rec(200, base, 2, "Second sentence.", Phase::Closed),
        sentence_rec(300, base, 3, "Third sentence.", Phase::Closed),
    ];
    replay_into_driver(Arc::clone(&driver), records, clock, base);

    // P1: Only 1 closed translation task is spawned at a time; #2 and #3 remain queued.
    assert_eq!(spawner.pending_count(), 1);
    assert_eq!(
        driver.lock().expect("lock").engine().queued_closed_count(),
        2
    );

    assert!(spawner.run_next());
    driver.lock().expect("lock").drain_inbox();
    assert_eq!(spawner.pending_count(), 1);
    assert_eq!(
        driver.lock().expect("lock").engine().queued_closed_count(),
        1
    );

    assert!(spawner.run_next());
    driver.lock().expect("lock").drain_inbox();
    assert_eq!(spawner.pending_count(), 1);
    assert_eq!(
        driver.lock().expect("lock").engine().queued_closed_count(),
        0
    );

    assert!(spawner.run_next());
    driver.lock().expect("lock").drain_inbox();
    assert_eq!(spawner.pending_count(), 0);

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(
        reqs.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![SentenceId(1), SentenceId(2), SentenceId(3)]
    );
}

#[test]
fn p2_closed_translation_attaches_recent_completed_context_pairs() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("하나.");
    translator.push_ok("둘.");
    translator.push_ok("셋.");
    translator.push_ok("넷.");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        context_pairs: 2,
        ..Default::default()
    };

    let deps = make_deps(cfg, clock.clone(), Arc::clone(&translator), reply, ui, None);
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "One.", Phase::Closed),
        sentence_rec(200, base, 2, "Two.", Phase::Closed),
        sentence_rec(300, base, 3, "Three.", Phase::Closed),
        sentence_rec(400, base, 4, "Four.", Phase::Closed),
    ];
    replay_into_driver(driver, records, clock, base);

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 4);
    assert!(reqs[0].context.is_empty());
    assert_eq!(
        reqs[1].context,
        vec![ContextPair {
            source: "One.".to_string(),
            translation: "하나.".to_string()
        }]
    );
    assert_eq!(
        reqs[2].context,
        vec![
            ContextPair {
                source: "One.".to_string(),
                translation: "하나.".to_string()
            },
            ContextPair {
                source: "Two.".to_string(),
                translation: "둘.".to_string()
            },
        ]
    );
    // Window of 2 keeps oldest-first [Two, Three], dropping One.
    assert_eq!(
        reqs[3].context,
        vec![
            ContextPair {
                source: "Two.".to_string(),
                translation: "둘.".to_string()
            },
            ContextPair {
                source: "Three.".to_string(),
                translation: "셋.".to_string()
            },
        ]
    );
}

#[test]
fn p3_open_partial_translation_checks_flag_min_chars_interval_diff_and_no_context() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 15,
        partial_interval_ms: 2_000,
        ..Default::default()
    };

    let deps = make_deps(cfg, clock.clone(), Arc::clone(&translator), reply, ui, None);
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    let records = vec![
        ready_rec(0),
        // Prior closed sentence to prove partial does NOT attach context.
        sentence_rec(100, base, 1, "Prior closed sentence.", Phase::Closed),
        // Too short (< 15 chars): must NOT trigger partial.
        sentence_rec(500, base, 2, "Short text", Phase::Open),
        // >= 15 chars: triggers partial #1 at t=1000.
        sentence_rec(1_000, base, 2, "This is long enough", Phase::Open),
        // Only 500ms later (< 2000ms): must NOT trigger partial.
        sentence_rec(1_500, base, 2, "This is long enough now", Phase::Open),
        // 2000ms after t=1000, but same text as t=1000? No, text changed at 1500; let's test same text first:
        // Wait: at t=3000 text is still "This is long enough now" -> triggers partial #2 at t=3000.
        sentence_rec(3_000, base, 2, "This is long enough now", Phase::Open),
        // 3000ms later (t=6000) with IDENTICAL text -> must NOT trigger partial.
        sentence_rec(6_000, base, 2, "This is long enough now", Phase::Open),
        // Changed text at t=6100 (>= 2000ms since t=3000) -> triggers partial #3.
        sentence_rec(
            6_100,
            base,
            2,
            "This is long enough now indeed",
            Phase::Open,
        ),
    ];
    replay_into_driver(driver, records, clock, base);

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 4); // 1 closed + 3 partials
    assert_eq!(reqs[0].id, SentenceId(1));
    assert_eq!(reqs[1].id, SentenceId(2));
    assert_eq!(reqs[1].text, "This is long enough");
    assert!(
        reqs[1].context.is_empty(),
        "P3: partial must have no context"
    );
    assert_eq!(reqs[2].text, "This is long enough now");
    assert!(reqs[2].context.is_empty());
    assert_eq!(reqs[3].text, "This is long enough now indeed");
    assert!(reqs[3].context.is_empty());

    // Now verify partial_translation = false prevents all partial calls.
    let translator_off = Arc::new(FakeTranslator::new());
    let cfg_off = Config {
        partial_translation: false,
        ..Default::default()
    };
    let clock_off = ManualClock::new(base);
    let deps_off = make_deps(
        cfg_off,
        clock_off.clone(),
        Arc::clone(&translator_off),
        Arc::new(FakeReplySuggester::new()),
        Arc::new(RecordingUiSink::new()),
        None,
    );
    let driver_off = Arc::new(Mutex::new(PipelineDriver::new(
        deps_off,
        Arc::new(InlineSpawner),
    )));
    let open_only = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "Long enough open sentence here", Phase::Open),
        sentence_rec(
            5_000,
            base,
            1,
            "Even longer open sentence here",
            Phase::Open,
        ),
    ];
    replay_into_driver(driver_off, open_only, clock_off, base);
    assert_eq!(translator_off.call_count(), 0);
}

#[test]
fn p4_partial_translation_allows_only_one_in_flight_at_a_time() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let spawner = Arc::new(ManualSpawner::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(deps, Arc::clone(&spawner))));

    // Two distinct open sentences arriving >= 2000ms apart while the first partial is still in flight.
    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "First open sentence long enough", Phase::Open),
        sentence_rec(
            3_000,
            base,
            2,
            "Second open sentence long enough",
            Phase::Open,
        ),
    ];
    replay_into_driver(Arc::clone(&driver), records, clock, base);

    // P4: Only one partial task is allowed in flight.
    assert_eq!(spawner.pending_count(), 1);
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.lock().expect("lock").drain_inbox();

    // Once the first partial finishes, the second eligible open sentence can start.
    assert_eq!(spawner.pending_count(), 1);
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.lock().expect("lock").drain_inbox();
    assert_eq!(translator.call_count(), 2);
}

#[test]
fn p5_stale_partial_result_is_dropped() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let spawner = Arc::new(ManualSpawner::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Step 1: Open sentence spawns a partial task.
    driver.send_caption(sentence_rec(0, base, 1, "Hello everyone in the chat", Phase::Open).event);
    assert_eq!(spawner.pending_count(), 1);

    // Step 2: Run the partial task NOW so FakeTranslator computes its result BEFORE cancel,
    // wait — to simulate a late result whose HTTP response arrived just after Closed finished,
    // let's enqueue a closed sentence, run the CLOSED task first, and THEN inject the old partial result!
    clock.advance_ms(500);
    driver.send_caption(
        sentence_rec(
            500,
            base,
            1,
            "Hello everyone in the chat today.",
            Phase::Closed,
        )
        .event,
    );
    // Spawner now holds [Partial(id=1, seq=1), Closed(id=1, seq=2)].
    assert_eq!(spawner.pending_count(), 2);

    // Complete the Closed translation FIRST (seq=2).
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // Verify UI currently shows the Closed translation.
    let before = final_entries_by_id(&ui);
    assert_eq!(
        before[&SentenceId(1)].translation.as_deref(),
        Some("[ko] Hello everyone in the chat today.")
    );

    // Now deliver a late Ok result for the older Partial (seq=1) directly into the engine!
    driver.send(rtt_pipeline::PipelineInput::TranslateResult {
        job_id: 1,
        sentence_id: SentenceId(1),
        seq: 1,
        kind: rtt_pipeline::TranslateKind::Partial,
        source_text: "Hello everyone in the chat".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "STALE PARTIAL TRANSLATION".to_string(),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 10,
                cached_input_tokens: 0,
                output_tokens: 5,
            },
            latency_ms: 50,
        }),
    });

    // P5: Stale partial must be dropped; UI entry still holds the newer Closed translation.
    let after = final_entries_by_id(&ui);
    assert_eq!(
        after[&SentenceId(1)].translation.as_deref(),
        Some("[ko] Hello everyone in the chat today.")
    );
    assert_eq!(after[&SentenceId(1)].state, EntryState::Done);
}

#[test]
fn p6_closing_sentence_cancels_in_flight_partial_translation() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let spawner = Arc::new(ManualSpawner::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(deps, Arc::clone(&spawner))));

    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "This sentence is still open", Phase::Open),
        sentence_rec(
            400,
            base,
            1,
            "This sentence is still open now.",
            Phase::Closed,
        ),
    ];
    replay_into_driver(Arc::clone(&driver), records, clock, base);

    // Both tasks are queued in ManualSpawner; the partial task's CancelToken was already cancelled on Closed!
    assert_eq!(spawner.pending_count(), 2);
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.lock().expect("lock").drain_inbox();

    // FakeTranslator returns Err(Cancelled) immediately when cancel token is set;
    // Cancelled must NOT increment errors.
    let mut d = driver.lock().expect("lock");
    d.tick();
    assert_eq!(d.engine().cost_meter().errors(), 0);

    let entries = final_entries_by_id(&ui);
    assert_eq!(
        entries[&SentenceId(1)].translation.as_deref(),
        Some("[ko] This sentence is still open now.")
    );
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
}

#[test]
fn p7_revised_closed_sentence_retranslates_and_updates_ui_and_history() {
    let dir = TempDir::new("p7-revision");
    let base = parse_rfc3339_timestamp("2026-11-24T20:45:12.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("음, 빨랐어.");
    translator.push_ok("둘째 문장.");
    translator.push_ok("와, 진짜 빠르네.");
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-p7", kst());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "Well, fast.", Phase::Closed),
        sentence_rec(200, base, 2, "Second line.", Phase::Closed),
        // S4/P7 revision of closed sentence #1:
        sentence_rec(400, base, 1, "Well, that was really fast.", Phase::Closed),
    ];
    replay_into_driver(driver, records, clock, base);

    let entries = final_entries_by_id(&ui);
    assert_eq!(
        entries[&SentenceId(1)].source,
        "Well, that was really fast."
    );
    assert_eq!(
        entries[&SentenceId(1)].translation.as_deref(),
        Some("와, 진짜 빠르네.")
    );

    // Reload history from disk: sentence #1 must be updated in place before sentence #2.
    let history = load_recent_history(dir.path(), 10);
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].source, "Well, that was really fast.");
    assert_eq!(
        history.entries[0].translation.as_deref(),
        Some("와, 진짜 빠르네.")
    );
    assert_eq!(history.entries[1].source, "Second line.");
}

#[test]
fn p8_closed_failure_retries_once_after_500ms_and_rate_limit_caps_at_10s() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    // Sentence 1: fail once (Network), then succeed on 500ms retry.
    translator.push_err(LlmError::Network("blip".to_string()));
    translator.push_ok("첫째 성공");
    // Sentence 2: fail twice (Timeout, Timeout) -> Failed, then move on to Sentence 3.
    translator.push_err(LlmError::Timeout);
    translator.push_err(LlmError::Timeout);
    // Sentence 3: RateLimited with 30_000ms (must cap to 10_000ms), then succeed.
    translator.push_err(LlmError::RateLimited {
        retry_after_ms: Some(30_000),
    });
    translator.push_ok("셋째 성공");

    let ui = Arc::new(RecordingUiSink::new());
    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_rec(0, base, 1, "One.", Phase::Closed).event);
    driver.send_caption(sentence_rec(0, base, 2, "Two.", Phase::Closed).event);
    driver.send_caption(sentence_rec(0, base, 3, "Three.", Phase::Closed).event);

    // Sentence 1 failed once; at +499ms it must NOT retry yet.
    assert_eq!(translator.call_count(), 1);
    clock.advance_ms(499);
    driver.tick();
    assert_eq!(translator.call_count(), 1);

    // At +500ms: Sentence 1 retries -> succeeds! Immediately dispatches Sentence 2 -> fails attempt 0.
    clock.advance_ms(1);
    driver.tick();
    assert_eq!(translator.call_count(), 3);
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(1)]
            .translation
            .as_deref(),
        Some("첫째 성공")
    );

    // Wait 500ms for Sentence 2 retry -> fails attempt 1 -> marked Failed -> dispatches Sentence 3 (429).
    clock.advance_ms(500);
    driver.tick();
    assert_eq!(translator.call_count(), 5);
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(2)].state,
        EntryState::Failed
    );

    // Sentence 3 got RateLimited(30_000) -> capped at 10_000ms.
    clock.advance_ms(9_999);
    driver.tick();
    assert_eq!(translator.call_count(), 5);

    clock.advance_ms(1);
    driver.tick();
    assert_eq!(translator.call_count(), 6);
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(3)]
            .translation
            .as_deref(),
        Some("셋째 성공")
    );
}

#[test]
fn p9_partial_pauses_above_5_queued_closed_and_resumes_at_3_or_fewer() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let spawner = Arc::new(ManualSpawner::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Push 7 closed sentences: #1 is in-flight, 6 are waiting in queue (> 5 -> pause partial).
    for i in 1..=7 {
        driver.send_caption(
            sentence_rec(
                i * 10,
                base,
                i,
                &format!("Closed sentence {i}."),
                Phase::Closed,
            )
            .event,
        );
    }
    assert_eq!(driver.engine().queued_closed_count(), 6);
    assert!(!driver.engine().is_partial_translation_active());

    // An eligible Open sentence must NOT start partial translation while paused.
    clock.advance_ms(3_000);
    driver.send_caption(
        sentence_rec(
            3_000,
            base,
            8,
            "Open sentence waiting for backlog to drain",
            Phase::Open,
        )
        .event,
    );
    assert_eq!(spawner.pending_count(), 1); // only closed #1

    // Drain closed #1 -> queue drops to 5 -> still paused (hysteresis: resume only at <= 3).
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    assert_eq!(driver.engine().queued_closed_count(), 5);
    assert!(!driver.engine().is_partial_translation_active());

    // Drain closed #2 -> queue drops to 4 -> still paused.
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    assert_eq!(driver.engine().queued_closed_count(), 4);
    assert!(!driver.engine().is_partial_translation_active());

    // Drain closed #3 -> queue drops to 3 (<= 3) -> partial resumes and dispatches #8!
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    assert_eq!(driver.engine().queued_closed_count(), 3);
    assert!(driver.engine().is_partial_translation_active());
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();

    assert!(translator.requests().iter().any(|r| r.id == SentenceId(8)));
}

#[test]
fn p10_hourly_budget_exceeded_pauses_partial_emits_notice_and_rechecks_after_5m() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    // Push one expensive translation: 1,000,000 input tokens at $0.75/1M = $0.75 in 30s window -> $90/hr!
    translator.push_action(FakeTranslateAction::ok_with_output(TranslateOutput {
        text: "비싼 번역".to_string(),
        usage: Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 1_000_000,
            cached_input_tokens: 0,
            output_tokens: 0,
        },
        latency_ms: 10,
    }));
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        max_hourly_usd: Some(1.0),
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_rec(0, base, 1, "Expensive line.", Phase::Closed).event);
    assert!(!driver.engine().is_partial_translation_active());
    assert_eq!(ui.notices().len(), 1);

    // Open sentence during the 5-minute pause must not trigger partial translation.
    clock.advance_ms(60_000);
    driver.send_caption(
        sentence_rec(
            60_000,
            base,
            2,
            "Open sentence while budget paused",
            Phase::Open,
        )
        .event,
    );
    assert_eq!(translator.call_count(), 1);

    // At 4m59s (299_000ms), still paused.
    clock.set(base.add_ms(299_000));
    driver.tick();
    assert!(!driver.engine().is_partial_translation_active());

    // After 5m + 1s (301_000ms), the old $0.75 entry fell out of the 5-minute rolling window -> $0/hr <= $1.0 -> resumes!
    clock.set(base.add_ms(301_000));
    driver.tick();
    assert!(driver.engine().is_partial_translation_active());
    // Partial translation for open sentence #2 should now fire.
    assert_eq!(translator.call_count(), 2);
}

#[test]
fn p11_missing_key_skips_llm_calls_and_continues_caption_recording() {
    let dir = TempDir::new("p11-missing-key");
    let base = parse_rfc3339_timestamp("2026-11-24T20:45:12.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-p11", kst());

    let mut deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&reply),
        Arc::clone(&ui),
        Some(store),
    );
    deps.llm_available = Arc::new(rtt_core::FixedAvailability(false));

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    assert_eq!(ui.notices().len(), 1);

    driver.send_caption(sentence_rec(0, base, 1, "Speaking without key", Phase::Open).event);
    driver.send_caption(sentence_rec(500, base, 1, "Speaking without key.", Phase::Closed).event);
    driver.send_command(UiCommand::RequestReply);

    assert_eq!(translator.call_count(), 0);
    assert_eq!(reply.call_count(), 0);

    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].source, "Speaking without key.");
    assert_eq!(entries[&SentenceId(1)].translation, None);

    // Closed caption was still persisted to history.
    let loaded = load_recent_history(dir.path(), 10);
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].source, "Speaking without key.");

    // Also verify runtime LlmError::MissingKey latches into missing-key mode.
    let clock2 = ManualClock::new(base);
    let translator2 = Arc::new(FakeTranslator::with_default_error(LlmError::MissingKey));
    let ui2 = Arc::new(RecordingUiSink::new());
    let deps2 = make_deps(
        Config::default(),
        clock2,
        Arc::clone(&translator2),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui2),
        None,
    );
    let mut driver2 = PipelineDriver::new(deps2, Arc::new(InlineSpawner));
    driver2.send_caption(sentence_rec(0, base, 1, "First.", Phase::Closed).event);
    driver2.send_caption(sentence_rec(100, base, 2, "Second.", Phase::Closed).event);
    // Only the first call hit the translator; once MissingKey was returned, #2 did not call it.
    assert_eq!(translator2.call_count(), 1);
    assert_eq!(ui2.notices().len(), 1);
}

#[test]
fn a4_2_delayed_and_failing_fake_llm_preserves_sentence_order_in_ui() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let translator = Arc::new(FakeTranslator::new());
    // #1: delayed success
    translator.push_action(FakeTranslateAction::ok("첫째").with_delay(Duration::from_millis(30)));
    // #2: transient error, then delayed retry success (using real time? Let's keep delay small)
    translator.push_err(LlmError::Network("transient".to_string()));
    translator.push_action(FakeTranslateAction::ok("둘째").with_delay(Duration::from_millis(10)));
    // #3: permanent failure (2 errors)
    translator.push_err(LlmError::Timeout);
    translator.push_err(LlmError::Timeout);
    // #4: fast success
    translator.push_ok("넷째");

    let ui = Arc::new(RecordingUiSink::new());
    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };

    let clock = ManualClock::new(base);
    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let handle = spawn_pipeline(deps).expect("spawn pipeline");

    let records = vec![
        ready_rec(0),
        sentence_rec(10, base, 1, "First.", Phase::Closed),
        sentence_rec(20, base, 2, "Second.", Phase::Closed),
        sentence_rec(30, base, 3, "Third.", Phase::Closed),
        sentence_rec(40, base, 4, "Fourth.", Phase::Closed),
    ];
    let source = Box::new(ReplaySource::new(records, ReplayMode::Immediate));
    source.run(handle.caption_sink(), StopToken::new());

    // Advance the manual clock in steps so the 500ms retries fire quickly without waiting 1s real time.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        clock.advance_ms(600);
        let final_map = final_entries_by_id(&ui);
        if final_map
            .get(&SentenceId(4))
            .is_some_and(|e| e.state == EntryState::Done)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    handle.join();

    let final_map = final_entries_by_id(&ui);
    let ids: Vec<SentenceId> = final_map.keys().copied().collect();
    assert_eq!(
        ids,
        vec![SentenceId(1), SentenceId(2), SentenceId(3), SentenceId(4)]
    );
    assert_eq!(
        final_map[&SentenceId(1)].translation.as_deref(),
        Some("첫째")
    );
    assert_eq!(final_map[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(
        final_map[&SentenceId(2)].translation.as_deref(),
        Some("둘째")
    );
    assert_eq!(final_map[&SentenceId(2)].state, EntryState::Done);
    assert_eq!(final_map[&SentenceId(3)].state, EntryState::Failed);
    assert_eq!(
        final_map[&SentenceId(4)].translation.as_deref(),
        Some("넷째")
    );
    assert_eq!(final_map[&SentenceId(4)].state, EntryState::Done);
}

#[test]
fn r1_request_reply_ignored_while_generating() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::new(RecordingUiSink::new()),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    driver.send_caption(sentence_rec(0, base, 1, "How is it going?", Phase::Open).event);
    driver.send_command(UiCommand::RequestReply);
    driver.send_command(UiCommand::RequestReply);
    driver.send_command(UiCommand::RequestReply);

    // Only 1 reply task queued despite 3 requests.
    assert!(spawner.run_next_of(WorkerKind::Reply));
    assert!(!spawner.run_next_of(WorkerKind::Reply));
    driver.drain_inbox();
    assert_eq!(reply.call_count(), 1);
}

#[test]
fn r2_reply_context_filters_by_age_includes_open_and_falls_back_to_recent_6() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());

    let cfg = Config {
        partial_translation: false,
        reply_context_seconds: 180,
        reply_context_lines: 4,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::new(RecordingUiSink::new()),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // 2 old sentences at t=0..10s, then 5 fresh sentences at t=200s..204s including an Open one.
    driver.send_caption(sentence_rec(0, base, 1, "Old 1.", Phase::Closed).event);
    driver.send_caption(sentence_rec(10_000, base, 2, "Old 2.", Phase::Closed).event);
    clock.set(base.add_ms(200_000));
    driver.send_caption(sentence_rec(200_000, base, 3, "Fresh 3.", Phase::Closed).event);
    driver.send_caption(sentence_rec(201_000, base, 4, "Fresh 4.", Phase::Closed).event);
    driver.send_caption(sentence_rec(202_000, base, 5, "Fresh 5.", Phase::Closed).event);
    driver.send_caption(sentence_rec(203_000, base, 6, "Fresh 6.", Phase::Closed).event);
    driver.send_caption(sentence_rec(204_000, base, 7, "Open 7", Phase::Open).event);
    clock.set(base.add_ms(205_000));

    driver.send_command(UiCommand::RequestReply);
    let req1 = reply.requests().pop().expect("first reply req");
    // Max 4 fresh lines, oldest first, including the currently Open sentence!
    assert_eq!(
        req1.lines,
        vec!["Fresh 4.", "Fresh 5.", "Fresh 6.", "Open 7"]
    );

    // Advance far past reply_context_seconds (e.g. +10 minutes) so NO sentence is fresh:
    // R2 fallback must pick the most recent 6 regardless of age, oldest first.
    clock.advance_ms(600_000);
    driver.send_command(UiCommand::RequestReply);
    let req2 = reply.requests().pop().expect("second reply req");
    assert_eq!(
        req2.lines,
        vec!["Old 2.", "Fresh 3.", "Fresh 4.", "Fresh 5.", "Fresh 6.", "Open 7"]
    );
}

#[test]
fn r3_request_reply_with_no_captions_fails_without_calling_llm() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 0);
    assert!(ui.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));
}

struct ClockAdvancingSuggester {
    clock: ManualClock,
    steps: Vec<(i64, String)>,
}

impl ReplySuggester for ClockAdvancingSuggester {
    fn suggest(
        &self,
        _req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        _cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        let mut acc = String::new();
        for (delta_ms, chunk) in &self.steps {
            self.clock.advance_ms(*delta_ms);
            acc.push_str(chunk);
            on_delta(&acc);
        }
        Ok(ReplyOutput {
            raw: acc,
            parsed: None,
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 100,
                cached_input_tokens: 0,
                output_tokens: 40,
            },
        })
    }
}

#[test]
fn r4_reply_deltas_throttled_to_at_most_once_per_100ms() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());

    // Stream 5 chunks at t=0, +20ms, +40ms, +60ms (all <100ms), then +100ms.
    let suggester = Arc::new(ClockAdvancingSuggester {
        clock: clock.clone(),
        steps: vec![
            (0, "a".to_string()),
            (20, "b".to_string()),
            (20, "c".to_string()),
            (20, "d".to_string()),
            (60, "e".to_string()), // total elapsed since first delta = 120ms >= 100ms
        ],
    });

    let deps = PipelineDeps {
        config: Config::default(),
        store: None,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: suggester,
        ui: ui.clone(),
        clock: Arc::new(clock.clone()),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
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
    };

    // Use ManualSpawner so deltas are emitted into inbox as clock advances, then processed individually!
    // Actually, for exact timing per delta, feed ReplyDelta inputs directly at controlled clock times:
    let spawner = Arc::new(ManualSpawner::new());
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));
    driver.send_caption(sentence_rec(0, base, 1, "Hello.", Phase::Closed).event);
    driver.send_command(UiCommand::RequestReply);

    // Clear initial empty Generating update, then feed 5 deltas via PipelineInput at t=0, 20, 40, 80, 100ms.
    ui.clear();
    let job_id = 2; // job 1 was closed translation for "Hello.", job 2 is reply
    driver.send(rtt_pipeline::PipelineInput::ReplyDelta {
        job_id,
        text: "a".to_string(),
    });
    clock.advance_ms(20);
    driver.send(rtt_pipeline::PipelineInput::ReplyDelta {
        job_id,
        text: "ab".to_string(),
    });
    clock.advance_ms(20);
    driver.send(rtt_pipeline::PipelineInput::ReplyDelta {
        job_id,
        text: "abc".to_string(),
    });
    clock.advance_ms(40);
    driver.send(rtt_pipeline::PipelineInput::ReplyDelta {
        job_id,
        text: "abcd".to_string(),
    });
    clock.advance_ms(20); // now 100ms after first delta
    driver.send(rtt_pipeline::PipelineInput::ReplyDelta {
        job_id,
        text: "abcde".to_string(),
    });

    let generating: Vec<String> = ui
        .updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Reply(ReplyState::Generating { text }) => Some(text),
            _ => None,
        })
        .collect();

    // Only t=0 ("a") and t=100 ("abcde") should pass the 100ms throttle!
    assert_eq!(generating, vec!["a", "abcde"]);
}

struct BarrierReplySuggester {
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl ReplySuggester for BarrierReplySuggester {
    fn suggest(
        &self,
        _req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        _cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        self.entered.wait();
        on_delta("partial reply");
        self.release.wait();
        Ok(ReplyOutput {
            raw: "final reply".to_string(),
            parsed: None,
            usage: Usage::default(),
        })
    }
}

#[test]
fn r5_reply_runs_on_separate_thread_without_blocking_translation() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let suggester = Arc::new(BarrierReplySuggester {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = PipelineDeps {
        config: Config::default(),
        store: None,
        translator: translator.clone(),
        reply_suggester: suggester,
        ui: ui.clone(),
        clock: Arc::new(ManualClock::new(base)),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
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
    };

    let handle = spawn_pipeline(deps).expect("spawn pipeline");
    handle.send_caption(sentence_rec(0, base, 1, "Initial caption.", Phase::Closed).event);
    handle.send_command(UiCommand::RequestReply);

    // Wait until reply worker is actively blocked inside `suggest`.
    entered.wait();

    // While reply is blocked, send a second closed sentence and assert translation still completes!
    handle.send_caption(
        sentence_rec(
            100,
            base,
            2,
            "Translated while reply blocked.",
            Phase::Closed,
        )
        .event,
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut translated_second = false;
    while Instant::now() < deadline {
        if final_entries_by_id(&ui)
            .get(&SentenceId(2))
            .is_some_and(|e| e.state == EntryState::Done)
        {
            translated_second = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // Release reply thread before joining.
    release.wait();
    handle.join();

    assert!(
        translated_second,
        "R5: translation must complete while reply generation is blocked on its own thread"
    );
}

#[test]
fn a4_4_pipeline_continues_with_broken_config_broken_usage_and_write_failure() {
    let dir = TempDir::new("a4-4-resilient");
    fs::write(dir.path().join("config.json"), "{ broken config").expect("write broken cfg");
    fs::write(dir.path().join("usage.json"), "{ broken usage").expect("write broken usage");

    let cfg_loaded = load_config(dir.path());
    assert_eq!(cfg_loaded.notices.len(), 1);

    // Use a blocked path for writes to guarantee disk write failures.
    let blocked = dir.path().join("readonly_blocker");
    fs::write(&blocked, "blocker file").expect("write blocker");

    let base = parse_rfc3339_timestamp("2026-11-24T20:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(&blocked, "sess-ro", kst());

    let deps = make_deps(
        cfg_loaded.config,
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    )
    .with_startup_notices(cfg_loaded.notices);

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(sentence_rec(0, base, 1, "Keep running.", Phase::Closed).event);
    clock.advance_ms(16_000);
    driver.tick();
    driver.send_caption(sentence_rec(16_000, base, 2, "Still running.", Phase::Closed).event);
    clock.advance_ms(16_000);
    driver.tick();

    // App logic kept translating despite broken config and failing disk writes.
    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries[&SentenceId(2)].state, EntryState::Done);
    // Notices were emitted, and repeated write failures did not spam unbounded notices.
    assert!(ui.notices().len() <= 4);
}

#[test]
fn a4_5_midnight_rollover_resets_today_cost_and_preserves_previous_day_in_usage_file() {
    let dir = TempDir::new("a4-5-midnight");
    let t_before = parse_rfc3339_timestamp("2026-11-24T23:59:50.000+09:00").expect("ts before");
    let t_after = parse_rfc3339_timestamp("2026-11-25T00:00:05.000+09:00").expect("ts after");

    let clock = ManualClock::new(t_before);
    let translator = Arc::new(FakeTranslator::new());
    // 100,000 input tokens at $0.75/1M = $0.075 each.
    let make_out = |text: &str| {
        FakeTranslateAction::ok_with_output(TranslateOutput {
            text: text.to_string(),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 100_000,
                cached_input_tokens: 0,
                output_tokens: 0,
            },
            latency_ms: 10,
        })
    };
    translator.push_action(make_out("자정 전"));
    translator.push_action(make_out("자정 후"));

    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-mid", kst());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_rec(0, t_before, 1, "Before midnight.", Phase::Closed).event);
    assert!((driver.engine().cost_meter().today_usd() - 0.075).abs() < 1e-9);
    assert!((driver.engine().cost_meter().session_usd() - 0.075).abs() < 1e-9);

    // Cross local midnight and tick -> today resets to 0 and 2026-11-24 is flushed to disk!
    clock.set(t_after);
    driver.tick();
    assert_eq!(driver.engine().cost_meter().current_day(), "2026-11-25");
    assert!((driver.engine().cost_meter().today_usd() - 0.0).abs() < 1e-9);

    // New translation on 2026-11-25 accumulates only on the new day while session keeps total.
    driver.send_caption(sentence_rec(0, t_after, 2, "After midnight.", Phase::Closed).event);
    assert!((driver.engine().cost_meter().today_usd() - 0.075).abs() < 1e-9);
    assert!((driver.engine().cost_meter().session_usd() - 0.150).abs() < 1e-9);

    driver.shutdown();

    let usage = load_usage(dir.path());
    assert_eq!(usage.days.get("2026-11-24"), Some(&0.075));
    assert_eq!(usage.days.get("2026-11-25"), Some(&0.075));
}

#[test]
fn t4_6_startup_loads_recent_300_history_entries_once() {
    let dir = TempDir::new("t4-6-history300");
    let base = parse_rfc3339_timestamp("2026-11-24T10:00:00.000+09:00").expect("ts");
    let store = DataStore::with_offset(dir.path(), "prev-session", kst());

    for i in 1..=350u64 {
        store
            .append_history(
                SentenceId(i),
                base.add_ms((i as i64) * 1000),
                format!("Sentence {i}."),
                format!("문장 {i}."),
                "gpt-5.4-mini",
            )
            .expect("append history");
    }

    let ui = Arc::new(RecordingUiSink::new());
    let clock = ManualClock::new(base.add_ms(400_000));
    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(DataStore::with_offset(dir.path(), "new-session", kst())),
    );
    let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    let loaded_events: Vec<Vec<LogEntry>> = ui
        .updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::HistoryLoaded(entries) => Some(entries),
            _ => None,
        })
        .collect();

    assert_eq!(loaded_events.len(), 1);
    assert_eq!(loaded_events[0].len(), 300);
    assert_eq!(loaded_events[0][0].source, "Sentence 51.");
    assert_eq!(loaded_events[0][299].source, "Sentence 350.");
}

#[test]
fn a4_6_ten_minute_fixture_replay_translation_counts() {
    // Realistic 10-minute (600,000ms) caption stream:
    // 120 sentences (1 every 5 seconds). Each sentence grows across 5 open snapshots
    // (at +500ms, +1200ms, +2200ms, +3200ms, +4200ms) and closes at +4800ms -> 720 events total.
    let base = Timestamp::from_millis(1_795_500_000_000);
    let mut records = Vec::with_capacity(721);
    records.push(ready_rec(0));

    for idx in 0..120u64 {
        let id = idx + 1;
        let t0 = idx * 5_000;
        records.push(sentence_rec(
            t0 + 500,
            base,
            id,
            "Yeah I think",
            Phase::Open,
        )); // 12 chars (< 15)
        records.push(sentence_rec(
            t0 + 1_200,
            base,
            id,
            "Yeah I think we should",
            Phase::Open,
        )); // 22 chars -> partial #1
        records.push(sentence_rec(
            t0 + 2_200,
            base,
            id,
            "Yeah I think we should probably try",
            Phase::Open,
        )); // +1000ms (< 2000ms) -> skipped
        records.push(sentence_rec(
            t0 + 3_200,
            base,
            id,
            "Yeah I think we should probably try that idea",
            Phase::Open,
        )); // +2000ms -> partial #2
        records.push(sentence_rec(
            t0 + 4_200,
            base,
            id,
            "Yeah I think we should probably try that idea tonight",
            Phase::Open,
        )); // +1000ms -> skipped
        records.push(sentence_rec(
            t0 + 4_800,
            base,
            id,
            "Yeah I think we should probably try that idea tonight.",
            Phase::Closed,
        )); // closed -> final translation
    }

    // Run 1: partial_translation = true
    let clock_on = ManualClock::new(base);
    let translator_on = Arc::new(FakeTranslator::new());
    let cfg_on = Config {
        partial_translation: true,
        ..Default::default()
    };
    let driver_on = Arc::new(Mutex::new(PipelineDriver::new(
        make_deps(
            cfg_on,
            clock_on.clone(),
            Arc::clone(&translator_on),
            Arc::new(FakeReplySuggester::new()),
            Arc::new(RecordingUiSink::new()),
            None,
        ),
        Arc::new(InlineSpawner),
    )));
    replay_into_driver(driver_on, records.clone(), clock_on, base);
    let calls_partial_on = translator_on.call_count();

    // Run 2: partial_translation = false
    let clock_off = ManualClock::new(base);
    let translator_off = Arc::new(FakeTranslator::new());
    let cfg_off = Config {
        partial_translation: false,
        ..Default::default()
    };
    let driver_off = Arc::new(Mutex::new(PipelineDriver::new(
        make_deps(
            cfg_off,
            clock_off.clone(),
            Arc::clone(&translator_off),
            Arc::new(FakeReplySuggester::new()),
            Arc::new(RecordingUiSink::new()),
            None,
        ),
        Arc::new(InlineSpawner),
    )));
    replay_into_driver(driver_off, records, clock_off, base);
    let calls_partial_off = translator_off.call_count();

    println!(
        "A4.6 10-min fixture (120 sentences, 720 caption events): partial_on={calls_partial_on} calls, partial_off={calls_partial_off} calls"
    );

    assert_eq!(calls_partial_off, 120);
    // 2 partials + 1 closed per sentence = 360 calls (50% fewer than naive 720 calls).
    assert_eq!(calls_partial_on, 360);
}

#[test]
fn c_rt_2_spawn_pipeline_stops_within_500ms_on_stop_token() {
    let dir = TempDir::new("crt2-stop");
    let base = parse_rfc3339_timestamp("2026-11-24T21:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-stop", kst());

    let deps = make_deps(
        Config::default(),
        clock,
        translator,
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let handle = spawn_pipeline(deps).expect("spawn pipeline");
    handle.send_caption(sentence_rec(0, base, 1, "Quick stop test.", Phase::Closed).event);

    let wait_deadline = Instant::now() + Duration::from_secs(2);
    let translated = loop {
        if ui.entries().iter().any(|e| {
            e.id == SentenceId(1) && e.state == EntryState::Done && e.translation.is_some()
        }) {
            break true;
        }
        if Instant::now() >= wait_deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        translated,
        "expected sentence #1 translation to complete within 2s before shutdown"
    );

    let started = Instant::now();
    handle.join();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "C-RT-2: pipeline must stop within 500ms, took {elapsed:?}"
    );
    assert!(
        dir.path().join("usage.json").exists(),
        "usage.json should be flushed on shutdown"
    );
}

#[test]
fn r4_real_reply_suggester_streaming_delivers_final_output() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    reply.push_action(FakeReplyAction::ok_chunks(
        vec!["▶ Hi.\n안녕.\n".to_string(), "Hey!\n야!".to_string()],
        None,
        Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 200,
            cached_input_tokens: 0,
            output_tokens: 50,
        },
    ));
    let ui = Arc::new(RecordingUiSink::new());
    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        reply,
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(sentence_rec(0, base, 1, "Hi.", Phase::Closed).event);
    driver.send_command(UiCommand::RequestReply);

    assert!(ui.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Done(out)) if out.raw == "▶ Hi.\n안녕.\nHey!\n야!"
    )));
}

#[test]
fn t4_5_stats_emitted_every_1s_and_usage_saved_every_15s() {
    let dir = TempDir::new("t4-5-cadence");
    let base = parse_rfc3339_timestamp("2026-11-24T12:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-t45", kst());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_rec(0, base, 1, "Cost meter test.", Phase::Closed).event);

    // First tick emits initial StatsSnapshot.
    driver.tick();
    // Tick at +500ms must NOT emit a second StatsSnapshot.
    clock.advance_ms(500);
    driver.tick();
    // Tick at +1000ms emits second StatsSnapshot.
    clock.advance_ms(500);
    driver.tick();

    let stats_count = ui
        .updates()
        .into_iter()
        .filter(|u| matches!(u, UiUpdate::Stats(_)))
        .count();
    assert_eq!(stats_count, 2);

    // Before 15s, usage.json is not yet written.
    clock.advance_ms(13_000); // total +14s
    driver.tick();
    assert!(!dir.path().join("usage.json").exists());

    // At +15s, usage.json is persisted.
    clock.advance_ms(1_000); // total +15s
    driver.tick();
    assert!(dir.path().join("usage.json").exists());
    let loaded = load_usage(dir.path());
    assert!(loaded.days.get("2026-11-24").copied().unwrap_or(0.0) > 0.0);
}

#[test]
fn pt7_live_price_update_transitions_unpriced_to_priced_without_restart() {
    let base = parse_rfc3339_timestamp("2026-11-27T10:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());

    let make_out = |text: &str| {
        FakeTranslateAction::ok_with_output(TranslateOutput {
            text: text.to_string(),
            usage: Usage {
                model: "gpt-4o-mini".to_string(),
                input_tokens: 1_000_000,
                cached_input_tokens: 0,
                output_tokens: 1_000_000,
            },
            latency_ms: 10,
        })
    };
    translator.push_action(make_out("첫 호출"));
    translator.push_action(make_out("둘째 호출"));

    let ui = Arc::new(RecordingUiSink::new());
    let shared_prices = SharedPriceTable::new(PriceTable::with_defaults());
    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_with_prices(
        deps,
        Arc::new(InlineSpawner),
        rtt_pipeline::TranslationSwitch::enabled(),
        None,
        shared_prices.clone(),
    );

    // Call 1: gpt-4o-mini has no price yet -> unpriced_model_seen == true, cost stays 0.
    driver.send_caption(sentence_rec(0, base, 1, "First sentence.", Phase::Closed).event);
    driver.tick();
    let stats_1 = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("stats after unpriced call");
    assert!(stats_1.unpriced_model_seen);
    assert!((stats_1.session_usd - 0.0).abs() < 1e-9);
    assert!((stats_1.today_usd - 0.0).abs() < 1e-9);

    // Live price update (P-8) without restarting the pipeline.
    shared_prices.insert(
        "gpt-4o-mini",
        Price {
            input: 0.15,
            cached_input: 0.075,
            output: 0.60,
        },
    );

    // Call 2: same model now priced -> cost increases by $0.75 and unpriced_model_seen becomes false (P-9).
    clock.advance_ms(1_100);
    driver.send_caption(sentence_rec(1_100, base, 2, "Second sentence.", Phase::Closed).event);
    driver.tick();
    let stats_2 = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("stats after priced call");
    assert!(!stats_2.unpriced_model_seen);
    assert!((stats_2.session_usd - 0.75).abs() < 1e-9);
    assert!((stats_2.today_usd - 0.75).abs() < 1e-9);
}

const USAGE_DAY_1: &str = "2026-12-23";
const USAGE_DAY_2: &str = "2026-12-24";

struct UsageRig {
    dir: TempDir,
    clock: ManualClock,
    ui: Arc<RecordingUiSink>,
    translator: Arc<FakeTranslator>,
}

impl UsageRig {
    /// Starts at noon local time on [`USAGE_DAY_1`].
    fn new(prefix: &str) -> Self {
        let base = parse_rfc3339_timestamp("2026-12-23T12:00:00.000+09:00").expect("ts");
        Self {
            dir: TempDir::new(prefix),
            clock: ManualClock::new(base),
            ui: Arc::new(RecordingUiSink::new()),
            translator: Arc::new(FakeTranslator::new()),
        }
    }

    fn deps(&self) -> PipelineDeps {
        make_deps(
            Config::default(),
            self.clock.clone(),
            Arc::clone(&self.translator),
            Arc::new(FakeReplySuggester::new()),
            Arc::clone(&self.ui),
            Some(DataStore::with_offset(self.dir.path(), "usage", kst())),
        )
    }

    fn driver(&self) -> PipelineDriver<InlineSpawner> {
        PipelineDriver::new(self.deps(), Arc::new(InlineSpawner))
    }

    fn next_day(&self) {
        self.clock.advance_ms(86_400_000);
    }

    fn saved(&self, day: &str) -> Option<f64> {
        load_usage(self.dir.path()).days.get(day).copied()
    }

    fn save_failures(&self) -> usize {
        self.ui
            .updates()
            .iter()
            .filter(|u| matches!(u, UiUpdate::Notice(n) if n.starts_with("Could not save usage")))
            .count()
    }

    fn wait_for_session_usd(&self, usd: f64) {
        let give_up = Instant::now() + Duration::from_secs(5);
        while !self
            .ui
            .updates()
            .iter()
            .any(|u| matches!(u, UiUpdate::Stats(s) if (s.session_usd - usd).abs() < 1e-9))
        {
            assert!(Instant::now() < give_up, "session cost never reached {usd}");
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn billed(usd_micros: u64) -> CaptionEvent {
    CaptionEvent::AudioBilled {
        audio_ms: 1_000,
        usd_micros,
    }
}

#[test]
fn usage_flushes_match_whole_day_rounding_despite_external_spend() {
    for external in [0.0, 0.01] {
        let rig = UsageRig::new("usage-rounding");
        let mut driver = rig.driver();
        for id in 1..=2 {
            rig.translator
                .push_action(FakeTranslateAction::ok_with_output(TranslateOutput {
                    text: "ok".to_string(),
                    usage: Usage {
                        model: "gpt-5.4-mini".to_string(),
                        input_tokens: 51,
                        cached_input_tokens: 0,
                        output_tokens: 20,
                    },
                    latency_ms: 1,
                }));
            let at = rtt_core::Clock::now(&rig.clock);
            driver.send_caption(sentence_rec(0, at, id, "Hello there.", Phase::Closed).event);
            rig.clock.advance_ms(15_000);
            driver.tick();
            if id == 1 {
                assert_eq!(rig.saved(USAGE_DAY_1), Some(0.000128));
                add_day_cost(rig.dir.path(), USAGE_DAY_1, external).unwrap();
            }
        }
        let expected = rtt_store::round_usd_6(external + 0.000257);
        assert_eq!(rig.saved(USAGE_DAY_1), Some(expected));
        driver.shutdown();
        assert_eq!(rig.saved(USAGE_DAY_1), Some(expected));
    }
}

#[test]
fn failed_rollover_save_retries_on_the_15s_tick_or_shutdown() {
    for at_shutdown in [false, true] {
        let rig = UsageRig::new("usage-rollover-retry");
        let usage_path = rig.dir.path().join("usage.json");
        let mut driver = rig.driver();
        driver.send_caption(billed(1_500));
        fs::write(&usage_path, "").unwrap();
        rig.next_day();
        driver.tick();
        assert_eq!(fs::read_to_string(&usage_path).unwrap(), "");
        assert_eq!(rig.save_failures(), 1);

        // The file recovers; nothing is spent on the new day.
        fs::remove_file(&usage_path).unwrap();
        if at_shutdown {
            driver.shutdown();
        } else {
            // A failed save waits for the next interval instead of retrying every tick.
            rig.clock.advance_ms(14_000);
            driver.tick();
            assert!(!usage_path.exists());
            rig.clock.advance_ms(1_000);
            driver.tick();
        }
        assert_eq!(rig.saved(USAGE_DAY_1), Some(0.0015));
        assert_eq!(rig.saved(USAGE_DAY_2), None);
        driver.shutdown();
        assert_eq!(rig.saved(USAGE_DAY_1), Some(0.0015));
        assert_eq!(rig.save_failures(), 1);
    }
}

#[test]
fn stopped_engine_leaves_unsaved_spend_to_shutdown_without_a_notice() {
    let rig = UsageRig::new("usage-stopped");
    let deps = rig.deps();
    let stop = deps.stop.clone();
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(billed(1_500));
    stop.stop();
    rig.clock.advance_ms(15_000);
    driver.tick();
    assert_eq!(rig.saved(USAGE_DAY_1), None);
    driver.shutdown();
    assert_eq!(rig.saved(USAGE_DAY_1), Some(0.0015));
    assert_eq!(rig.save_failures(), 0);
}

#[test]
fn engine_and_external_spend_combine_across_flush_rollover_and_shutdown() {
    let rig = UsageRig::new("usage-external");
    add_day_cost(rig.dir.path(), USAGE_DAY_1, 0.1).unwrap();
    let mut driver = rig.driver();

    driver.send_caption(billed(10_000));
    add_day_cost(rig.dir.path(), USAGE_DAY_1, 0.2).unwrap();
    rig.clock.advance_ms(15_000);
    driver.tick();
    assert_eq!(rig.saved(USAGE_DAY_1), Some(0.31));
    assert_eq!(driver.engine().cost_meter().today_usd(), 0.31);

    driver.send_caption(billed(10_000));
    add_day_cost(rig.dir.path(), USAGE_DAY_1, 0.2).unwrap();
    rig.next_day();
    driver.tick();
    assert_eq!(rig.saved(USAGE_DAY_1), Some(0.52));
    assert_eq!(driver.engine().cost_meter().today_usd(), 0.0);

    driver.send_caption(billed(10_000));
    add_day_cost(rig.dir.path(), USAGE_DAY_2, 0.3).unwrap();
    driver.shutdown();
    assert_eq!(rig.saved(USAGE_DAY_1), Some(0.52));
    assert_eq!(rig.saved(USAGE_DAY_2), Some(0.31));
    assert_eq!(driver.engine().cost_meter().today_usd(), 0.31);
    assert!((driver.engine().cost_meter().session_usd() - 0.03).abs() < 1e-9);
}

#[test]
fn join_under_a_held_usage_lock_spends_one_shutdown_budget() {
    for quit in [false, true] {
        let rig = UsageRig::new("usage-join-locked");
        let lock = File::create(rig.dir.path().join("usage.json.lock")).unwrap();
        lock.lock().unwrap();

        let handle = spawn_pipeline(rig.deps()).expect("spawn pipeline");
        handle.send_caption(billed(1_000));
        rig.wait_for_session_usd(0.001);
        rig.next_day();
        handle.send_caption(billed(2_000));
        rig.wait_for_session_usd(0.003);
        // The overdue periodic save starts within one 50 ms tick and waits 200 ms for each of the
        // two unsaved days, so this lands in the middle of it.
        thread::sleep(Duration::from_millis(120));

        if quit {
            handle.send_command(UiCommand::Quit);
        }
        let started = Instant::now();
        handle.join();
        let elapsed = started.elapsed();
        assert!(
            (Duration::from_millis(240)..Duration::from_millis(500)).contains(&elapsed),
            "quit={quit} join took {elapsed:?}"
        );
        assert!(!rig.dir.path().join("usage.json").exists());
        assert_eq!(rig.save_failures(), 1);
    }
}

#[test]
fn audio_billed_right_before_stop_is_saved() {
    for _ in 0..10 {
        let rig = UsageRig::new("usage-billed-stop");
        let handle = spawn_pipeline(rig.deps()).expect("spawn pipeline");
        handle.send_caption(billed(1_500));
        handle.join();
        assert_eq!(rig.saved(USAGE_DAY_1), Some(0.0015));
    }
}

#[test]
fn stopping_shared_token_exits_despite_continuous_audio_billed() {
    let rig = UsageRig::new("usage-stop-token");
    let deps = rig.deps();
    let stop = deps.stop.clone();
    let handle = spawn_pipeline(deps).expect("spawn pipeline");
    let sink = handle.caption_sink();
    let producer_stop = StopToken::new();
    let ps = producer_stop.clone();
    let producer = thread::spawn(move || {
        while !ps.is_stopped() {
            sink(billed(100));
            thread::sleep(Duration::from_millis(10));
        }
    });
    let wait_start = Instant::now();
    while !rig
        .ui
        .updates()
        .iter()
        .any(|u| matches!(u, UiUpdate::Stats(s) if s.session_usd > 0.0))
    {
        assert!(wait_start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(5));
    }

    let stopped_at = Instant::now();
    stop.stop();
    while rig.saved(USAGE_DAY_1).is_none() {
        assert!(
            stopped_at.elapsed() < Duration::from_millis(500),
            "pipeline failed to exit within 500ms while AudioBilled kept arriving"
        );
        thread::sleep(Duration::from_millis(5));
    }
    producer_stop.stop();
    let _ = producer.join();
    handle.join();
}

#[test]
fn audio_billed_behind_many_queued_events_before_stop_is_saved() {
    for direct_stop in [false, true] {
        let rig = UsageRig::new("usage-many-queued");
        let lock = File::create(rig.dir.path().join("usage.json.lock")).unwrap();
        lock.lock().unwrap();

        let deps = rig.deps();
        let stop = deps.stop.clone();
        let handle = spawn_pipeline(deps).expect("spawn pipeline");
        handle.send_caption(billed(2_000));
        rig.wait_for_session_usd(0.002);
        rig.clock.advance_ms(15_000);
        // Let the 50 ms tick enter the 200 ms lock wait so queued events back up behind it.
        thread::sleep(Duration::from_millis(80));

        for _ in 0..100 {
            handle.send_caption(CaptionEvent::Status(SourceStatus::Ready));
        }
        handle.send_caption(billed(1_500));
        if direct_stop {
            stop.stop();
        } else {
            handle.stop();
        }
        drop(lock);
        handle.join();
        assert_eq!(
            rig.saved(USAGE_DAY_1),
            Some(0.0035),
            "direct_stop={direct_stop}"
        );
    }
}

#[test]
fn quit_command_before_join_cancels_inflight_usage_flush() {
    let rig = UsageRig::new("usage-quit-order");
    let lock = File::create(rig.dir.path().join("usage.json.lock")).unwrap();
    lock.lock().unwrap();

    let deps = rig.deps();
    let stop = deps.stop.clone();
    let handle = spawn_pipeline(deps).expect("spawn pipeline");
    handle.send_caption(billed(1_000));
    rig.wait_for_session_usd(0.001);
    rig.next_day();
    handle.send_caption(billed(2_000));
    rig.wait_for_session_usd(0.003);
    // Let the 50 ms tick enter the 2-day (400 ms) periodic flush under the held lock.
    thread::sleep(Duration::from_millis(100));

    // Reproduce AssembledRuntime::shutdown(): queue trailing AudioBilled + Quit via ui_command_sink,
    // wait for pipeline_stop before calling join().
    handle.send_caption(billed(1));
    let quit_sink = handle.ui_command_sink();
    let started = Instant::now();
    quit_sink(UiCommand::Quit);
    while !stop.is_stopped() {
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "Quit did not finish within one shutdown budget ({:?})",
            started.elapsed()
        );
        thread::sleep(Duration::from_millis(2));
    }
    handle.join();
    let elapsed = started.elapsed();
    assert!(
        (Duration::from_millis(240)..Duration::from_millis(500)).contains(&elapsed),
        "Quit-before-join took {elapsed:?}"
    );
    rig.wait_for_session_usd(0.003001);
    assert!(!rig.dir.path().join("usage.json").exists());
    assert_eq!(rig.save_failures(), 1);
}

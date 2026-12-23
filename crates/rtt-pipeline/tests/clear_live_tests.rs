//! Engine tests for `UiCommand::ClearLive` and `history_load_limit = 0`
//! (`docs/live-clear-plan.md` section 3.2 C-1..C-5, section 4.1 L-1, section 5 E-1..E-7).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{
    CancelToken, CaptionEvent, Config, EntryState, LlmError, Phase, ReplyOutput, ReplyRequest,
    ReplyState, ReplySuggester, SentenceId, SentenceUpdate, StopToken, Timestamp, UiCommand,
    UiUpdate, Usage,
};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, WorkerKind, NO_CAPTIONS_MESSAGE,
};
use rtt_store::{load_recent_history, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static CLEAR_TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = CLEAR_TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-clear-{prefix}-{}-{seq}",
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

fn sentence_ev(t_ms: i64, base: Timestamp, id: u64, text: &str, phase: Phase) -> CaptionEvent {
    CaptionEvent::Sentence(SentenceUpdate {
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
        at: base.add_ms(t_ms),
    })
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<dyn ReplySuggester>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
    history_load_limit: usize,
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
        history_load_limit,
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

#[test]
fn e1_clear_live_excludes_older_sentences_from_reply_and_fails_with_no_captions_when_empty() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&reply) as Arc<dyn ReplySuggester>,
        Arc::clone(&ui),
        None,
        300,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(0, base, 1, "Before clear one.", Phase::Closed));
    driver.send_caption(sentence_ev(
        1_000,
        base,
        2,
        "Before clear two.",
        Phase::Closed,
    ));
    clock.set(base.add_ms(2_000));

    // Clear everything before id 3 -> RequestReply has no remaining sentences -> NO_CAPTIONS_MESSAGE.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(3),
    });
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 0);
    assert!(ui.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));

    // Add sentence 3 -> RequestReply sees ONLY sentence 3 (fresh path).
    driver.send_caption(sentence_ev(
        3_000,
        base,
        3,
        "After clear three.",
        Phase::Closed,
    ));
    clock.set(base.add_ms(4_000));
    driver.send_command(UiCommand::RequestReply);
    let req_fresh = reply.requests().pop().expect("fresh reply request");
    assert_eq!(req_fresh.lines, vec!["After clear three."]);

    // Advance past reply_context_seconds so `fresh` is empty -> fallback `all` ALSO excludes < 3.
    clock.advance_ms(600_000);
    driver.send_command(UiCommand::RequestReply);
    let req_fallback = reply.requests().pop().expect("fallback reply request");
    assert_eq!(req_fallback.lines, vec!["After clear three."]);
}

#[test]
fn e2_clear_live_drops_pre_clear_pairs_from_translation_context() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫 번째 문장.");
    translator.push_ok("두 번째 문장.");
    translator.push_ok("세 번째 문장.");
    translator.push_ok("네 번째 문장.");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            context_pairs: 4,
            ..Config::default()
        },
        clock,
        Arc::clone(&translator),
        reply,
        ui,
        None,
        300,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Sentence 1 finishes before ClearLive.
    driver.send_caption(sentence_ev(0, base, 1, "Pre-clear one.", Phase::Closed));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // Sentence 2 is still in-flight when ClearLive arrives.
    driver.send_caption(sentence_ev(1_000, base, 2, "Pre-clear two.", Phase::Closed));
    assert_eq!(spawner.pending_count(), 1);

    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(3),
    });

    // Sentence 2 completes after ClearLive; its pair must NOT enter post-clear context.
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // Sentence 3 arrives after ClearLive -> must have EMPTY context.
    driver.send_caption(sentence_ev(
        2_000,
        base,
        3,
        "Post-clear three.",
        Phase::Closed,
    ));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // Sentence 4 arrives -> context must contain ONLY sentence 3.
    driver.send_caption(sentence_ev(
        3_000,
        base,
        4,
        "Post-clear four.",
        Phase::Closed,
    ));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 4);
    assert_eq!(reqs[2].id, SentenceId(3));
    assert!(
        reqs[2].context.is_empty(),
        "post-clear sentence 3 must have empty context, got: {:?}",
        reqs[2].context
    );
    assert_eq!(reqs[3].id, SentenceId(4));
    assert_eq!(reqs[3].context.len(), 1);
    assert_eq!(reqs[3].context[0].source, "Post-clear three.");
    assert_eq!(reqs[3].context[0].translation, "세 번째 문장.");
}

#[test]
fn e3_clear_live_keeps_in_flight_translation_emitting_done_upsert_and_persisting_history() {
    let dir = TempDir::new("e3");
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("진행 중 번역 완료.");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let store = DataStore::with_offset(dir.path(), "e3-session", kst());

    let deps = make_deps(
        Config {
            partial_translation: false,
            history_enabled: true,
            ..Config::default()
        },
        clock,
        Arc::clone(&translator),
        reply,
        Arc::clone(&ui),
        Some(store),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    driver.send_caption(sentence_ev(
        0,
        base,
        1,
        "In-flight before clear.",
        Phase::Closed,
    ));
    assert_eq!(spawner.pending_count(), 1);

    // ClearLive must NOT cancel the in-flight translation (C-5).
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });

    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    let done_upsert = ui.entries().into_iter().any(|e| {
        e.id == SentenceId(1)
            && e.state == EntryState::Done
            && e.translation.as_deref() == Some("진행 중 번역 완료.")
    });
    assert!(
        done_upsert,
        "in-flight pre-clear sentence must still emit EntryUpsert(Done)"
    );

    let persisted = load_recent_history(dir.path(), 10);
    assert_eq!(persisted.entries.len(), 1);
    assert_eq!(persisted.entries[0].source, "In-flight before clear.");
    assert_eq!(
        persisted.entries[0].translation.as_deref(),
        Some("진행 중 번역 완료.")
    );
}

#[test]
fn e4_clear_live_does_not_reemit_already_seen_snapshot_and_keeps_increasing_ids() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫 문장.");
    translator.push_ok("다음 문장.");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock,
        Arc::clone(&translator),
        reply,
        Arc::clone(&ui),
        None,
        300,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(0, base, 1, "Already seen line.", Phase::Closed));
    assert_eq!(translator.call_count(), 1);

    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });

    // Re-sending the same snapshot for sentence 1 after ClearLive must NOT re-translate or create a new id.
    driver.send_caption(sentence_ev(
        500,
        base,
        1,
        "Already seen line.",
        Phase::Closed,
    ));
    assert_eq!(
        translator.call_count(),
        1,
        "duplicate pre-clear snapshot must not trigger a new translation"
    );

    // Subsequent new sentence continues with id > previous max (1 -> 2).
    driver.send_caption(sentence_ev(
        1_000,
        base,
        2,
        "Brand new sentence.",
        Phase::Closed,
    ));
    assert_eq!(translator.call_count(), 2);
    let last = ui.entries().pop().expect("latest entry");
    assert!(last.id > SentenceId(1));
    assert_eq!(last.id, SentenceId(2));
}

struct LateDeltaAfterCancelSuggester {
    saw_cancelled: Arc<AtomicBool>,
}

impl ReplySuggester for LateDeltaAfterCancelSuggester {
    fn suggest(
        &self,
        _req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        self.saw_cancelled
            .store(cancel.is_cancelled(), Ordering::SeqCst);
        // Simulate a worker that still emits a late delta and a late Ok result even after cancel.
        on_delta("late streaming delta that must be ignored");
        Ok(ReplyOutput {
            raw: "late reply result that must be ignored".to_string(),
            parsed: None,
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 10,
                cached_input_tokens: 0,
                output_tokens: 5,
            },
        })
    }
}

#[test]
fn e5_clear_live_cancels_in_flight_reply_emits_idle_and_drops_late_deltas_and_result() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let saw_cancelled = Arc::new(AtomicBool::new(false));
    let reply = Arc::new(LateDeltaAfterCancelSuggester {
        saw_cancelled: Arc::clone(&saw_cancelled),
    });
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock,
        translator,
        reply,
        Arc::clone(&ui),
        None,
        300,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    driver.send_caption(sentence_ev(0, base, 1, "Need a reply.", Phase::Closed));
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(spawner.pending_count(), 1);

    // ClearLive cancels the in-flight reply and emits ReplyState::Idle.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    });

    let updates_after_clear = ui.updates();
    let reply_updates_before_late: Vec<ReplyState> = updates_after_clear
        .iter()
        .filter_map(|u| match u {
            UiUpdate::Reply(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reply_updates_before_late.last(),
        Some(&ReplyState::Idle),
        "ClearLive while generating must emit ReplyState::Idle"
    );

    // Now run the cancelled reply worker, which fires a late delta and a late Ok result.
    assert!(spawner.run_next_of(WorkerKind::Reply));
    driver.drain_inbox();
    driver.tick();

    assert!(
        saw_cancelled.load(Ordering::SeqCst),
        "CancelToken must be cancelled by ClearLive"
    );

    let reply_updates_after_late: Vec<ReplyState> = ui
        .updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Reply(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(
        reply_updates_after_late.len(),
        reply_updates_before_late.len(),
        "late delta and result from cancelled reply must emit zero additional UI updates"
    );
}

#[test]
fn e6_history_load_limit_zero_emits_empty_history_loaded_without_notices_and_still_prunes() {
    let dir = TempDir::new("e6");
    let history_dir = dir.path().join("history");
    fs::create_dir_all(&history_dir).expect("create history dir");

    // 2026-11-26 12:00 KST -> today is 2026-11-26; 2020-01-01 is way past retention_days=7.
    let now = Timestamp::from_millis(1_795_662_000_000);
    let old_file = history_dir.join("2020-01-01.jsonl");
    let recent_file = history_dir.join("2026-11-26.jsonl");
    fs::write(
        &old_file,
        "{\"id\":1,\"session\":\"old\",\"at\":\"2020-01-01T00:00:00.000+09:00\",\"source\":\"Old\",\"translation\":\"옛날\",\"model\":\"m\"}\n",
    )
    .expect("write old history");
    // Include both a valid line and a malformed line to prove limit=0 skips reading files
    // and produces zero notices.
    fs::write(
        &recent_file,
        "{\"id\":1,\"session\":\"prev\",\"at\":\"2026-11-26T09:00:00.000+09:00\",\"source\":\"Prev\",\"translation\":\"이전\",\"model\":\"m\"}\nnot-valid-json\n",
    )
    .expect("write recent history");

    // Direct store contract check (4.1 L-1): load_recent_history(0) returns empty with zero notices,
    // while non-zero limit would have loaded the valid entry (and noticed the malformed line).
    let direct = load_recent_history(dir.path(), 0);
    assert!(direct.entries.is_empty());
    assert!(direct.notices.is_empty());
    let nonzero = load_recent_history(dir.path(), 10);
    assert_eq!(nonzero.entries.len(), 2);
    assert!(!nonzero.notices.is_empty());

    let clock = ManualClock::new(now);
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "e6-session", kst());

    let deps = make_deps(
        Config {
            history_enabled: true,
            history_retention_days: 7,
            ..Config::default()
        },
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
        0,
    );
    let _driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    let updates = ui.updates();
    let history_batches: Vec<Vec<_>> = updates
        .iter()
        .filter_map(|u| match u {
            UiUpdate::HistoryLoaded(entries) => Some(entries.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(history_batches.len(), 1);
    assert!(
        history_batches[0].is_empty(),
        "history_load_limit=0 must emit HistoryLoaded(vec![])"
    );

    let notices: Vec<String> = updates
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Notice(msg) => Some(msg),
            _ => None,
        })
        .collect();
    assert!(
        notices.is_empty(),
        "history_load_limit=0 must emit zero notices, got: {notices:?}"
    );

    assert!(
        !old_file.exists(),
        "retention pruning must still delete old history files when history_load_limit=0"
    );
    assert!(
        recent_file.exists(),
        "recent history file must remain untouched on disk"
    );
}

#[test]
fn e7_clear_live_floor_is_monotonic_and_never_decreases() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let deps = make_deps(
        Config {
            partial_translation: false,
            ..Config::default()
        },
        clock.clone(),
        translator,
        Arc::clone(&reply) as Arc<dyn ReplySuggester>,
        ui,
        None,
        300,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(0, base, 1, "First.", Phase::Closed));
    driver.send_caption(sentence_ev(1_000, base, 2, "Second.", Phase::Closed));
    driver.send_caption(sentence_ev(2_000, base, 3, "Third.", Phase::Closed));
    clock.set(base.add_ms(3_000));

    // Raise floor to 3, then send a smaller keep_from (1) -> floor must stay at 3.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(3),
    });
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(1),
    });

    driver.send_command(UiCommand::RequestReply);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(req.lines, vec!["Third."]);
}

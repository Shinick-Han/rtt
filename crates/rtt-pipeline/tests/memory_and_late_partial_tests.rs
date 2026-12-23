use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CancelToken, CaptionEvent, Clock, Config, EntryState, LlmError, Phase, SentenceId,
    SentenceUpdate, SourceStatus, StopToken, Timestamp, TranslateOutput, TranslateRequest,
    Translator, UiCommand, Usage,
};
use rtt_pipeline::{
    InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, WorkerKind, WorkerSpawner,
};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayRecord};

const EXPECTED_CAP: usize = 256;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-mem-lp-test-{prefix}-{}-{seq}",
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
    translator: Arc<dyn Translator>,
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

/// Acceptance 1: Replaying 10,000 sentences keeps `sentences` and `sentence_order`
/// bounded to `cap + active_count`, never evicts open/queued sentences, and safely
/// handles evicted IDs.
#[test]
fn mem_1_10000_sentences_bounded_by_cap_plus_active() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };
    let deps = make_deps(
        cfg,
        clock.clone(),
        translator,
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(ready_rec(0).event);

    let mut max_retained = 0usize;
    let mut max_order_len = 0usize;
    for i in 1..=10_000u64 {
        let t_open = i * 1_000;
        clock.set(base.add_ms(t_open as i64));
        driver.send_caption(
            sentence_rec(
                t_open,
                base,
                i,
                &format!("Line number {i} speaking"),
                Phase::Open,
            )
            .event,
        );
        let t_close = t_open + 500;
        clock.set(base.add_ms(t_close as i64));
        driver.send_caption(
            sentence_rec(
                t_close,
                base,
                i,
                &format!("Line number {i} done."),
                Phase::Closed,
            )
            .event,
        );
        max_retained = max_retained.max(driver.engine().retained_sentence_count());
        max_order_len = max_order_len.max(driver.engine().sentence_order_len());
    }

    assert!(
        driver.engine().retained_sentence_count() <= EXPECTED_CAP,
        "sentences len {} exceeded cap {EXPECTED_CAP}",
        driver.engine().retained_sentence_count()
    );
    assert!(
        driver.engine().sentence_order_len() <= EXPECTED_CAP,
        "sentence_order len {} exceeded cap {EXPECTED_CAP}",
        driver.engine().sentence_order_len()
    );
    // At most cap + 1 while one open sentence is active.
    assert!(
        max_retained <= EXPECTED_CAP + 1,
        "peak sentences len {max_retained} exceeded cap + 1"
    );
    assert!(
        max_order_len <= EXPECTED_CAP + 1,
        "peak sentence_order len {max_order_len} exceeded cap + 1"
    );

    // Late TranslateResult for an already-evicted ID must not panic.
    driver.send(rtt_pipeline::PipelineInput::TranslateResult {
        job_id: 999_999,
        sentence_id: SentenceId(1),
        seq: 2,
        kind: rtt_pipeline::TranslateKind::Closed,
        source_text: "Line number 1 done.".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "늦은 결과".to_string(),
            usage: Usage::default(),
            latency_ms: 10,
        }),
    });

    // Re-receiving a CaptionEvent for an evicted ID must also work without panic.
    clock.advance_ms(1_000);
    driver.send_caption(
        sentence_rec(
            10_002_000,
            base,
            1,
            "Re-emitted old id handled cleanly.",
            Phase::Closed,
        )
        .event,
    );
    assert!(driver.engine().retained_sentence_count() <= EXPECTED_CAP);
}

/// Active/open/queued sentences must NOT be evicted even when exceeding the cap,
/// and once drained the count must return to `<= cap`.
#[test]
fn mem_1b_active_and_queued_sentences_are_not_evicted_until_finished() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let spawner = Arc::new(ManualSpawner::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };
    let deps = make_deps(
        cfg,
        clock.clone(),
        translator,
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Enqueue 300 closed sentences while none have completed yet (#1 in-flight, 299 queued).
    for i in 1..=300u64 {
        clock.set(base.add_ms((i * 100) as i64));
        driver.send_caption(
            sentence_rec(
                i * 100,
                base,
                i,
                &format!("Backlog line {i}."),
                Phase::Closed,
            )
            .event,
        );
    }
    // None can be evicted while still queued/in-flight -> all 300 retained.
    assert_eq!(driver.engine().retained_sentence_count(), 300);

    // Drain all 300 closed translations.
    while spawner.run_next() {
        driver.drain_inbox();
    }

    // Once drained, retained count drops back to <= cap.
    assert_eq!(driver.engine().retained_sentence_count(), EXPECTED_CAP);
    assert_eq!(driver.engine().sentence_order_len(), EXPECTED_CAP);
}

/// Reference oracle reproducing the unbounded R2 `collect_reply_lines` algorithm.
fn reference_reply_lines(
    all_sentences: &[(Timestamp, String)],
    now: Timestamp,
    reply_context_seconds: u64,
    reply_context_lines: usize,
) -> Vec<String> {
    let max_age_ms = reply_context_seconds.saturating_mul(1_000);
    let fresh: Vec<&String> = all_sentences
        .iter()
        .filter(|(at, text)| {
            !text.trim().is_empty() && now.saturating_elapsed_ms(*at) <= max_age_ms
        })
        .map(|(_, text)| text)
        .collect();
    if !fresh.is_empty() {
        let start = fresh.len().saturating_sub(reply_context_lines);
        fresh[start..].iter().map(|s| (*s).clone()).collect()
    } else {
        let non_empty: Vec<&String> = all_sentences
            .iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(_, text)| text)
            .collect();
        let start = non_empty.len().saturating_sub(6);
        non_empty[start..].iter().map(|s| (*s).clone()).collect()
    }
}

/// Acceptance 2: Reply suggestion input lines over a 10,000-sentence replay match
/// the unbounded reference identically (fresh window, open sentence, stale 6-line fallback).
#[test]
fn mem_2_reply_context_identical_after_10000_sentences() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    let cfg = Config {
        partial_translation: false,
        reply_context_seconds: 180,
        reply_context_lines: 8,
        ..Default::default()
    };

    let deps = make_deps(
        cfg.clone(),
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::new(RecordingUiSink::new()),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    let mut oracle: Vec<(Timestamp, String)> = Vec::new();

    for i in 1..=10_000u64 {
        let t = i * 5_000; // 1 sentence every 5s
        let ts = base.add_ms(t as i64);
        let text = format!("Sentence {i} in long stream.");
        clock.set(ts);
        driver.send_caption(sentence_rec(t, base, i, &text, Phase::Closed).event);
        oracle.push((ts, text));

        if matches!(i, 500 | 5_000 | 10_000) {
            driver.send_command(UiCommand::RequestReply);
            let actual = reply.requests().pop().expect("reply req").lines;
            let expected = reference_reply_lines(
                &oracle,
                ts,
                cfg.reply_context_seconds,
                cfg.reply_context_lines,
            );
            assert_eq!(actual, expected, "mismatch at sentence {i}");
        }
    }

    // Add an Open sentence #10_001 and verify parity.
    let t_open = 10_001 * 5_000;
    let ts_open = base.add_ms(t_open as i64);
    let open_text = "Sentence 10001 still open".to_string();
    clock.set(ts_open);
    driver.send_caption(sentence_rec(t_open, base, 10_001, &open_text, Phase::Open).event);
    oracle.push((ts_open, open_text));

    driver.send_command(UiCommand::RequestReply);
    let actual_open = reply.requests().pop().expect("open reply req").lines;
    let expected_open = reference_reply_lines(
        &oracle,
        ts_open,
        cfg.reply_context_seconds,
        cfg.reply_context_lines,
    );
    assert_eq!(actual_open, expected_open, "mismatch with open sentence");

    // Advance 10 minutes (> reply_context_seconds) to verify fallback to recent 6.
    let ts_stale = ts_open.add_ms(600_000);
    clock.set(ts_stale);
    driver.send_command(UiCommand::RequestReply);
    let actual_stale = reply.requests().pop().expect("stale reply req").lines;
    let expected_stale = reference_reply_lines(
        &oracle,
        ts_stale,
        cfg.reply_context_seconds,
        cfg.reply_context_lines,
    );
    assert_eq!(
        actual_stale, expected_stale,
        "mismatch in stale 6-line fallback"
    );
    assert_eq!(actual_stale.len(), 6);
}

/// Acceptance 3a: Pre-close partial with matching text (except trailing punct/space) is NOT
/// cancelled on Close; when it arrives before Closed, UI shows it while keeping Translating,
/// and history/context remain untouched.
#[test]
fn late_partial_1_arriving_before_closed_updates_ui_keeping_translating_state() {
    let dir = TempDir::new("lp-1");
    let base = parse_rfc3339_timestamp("2026-11-25T16:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("중간 번역 먼저 도착");
    translator.push_ok("닫힌 최종 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let store = DataStore::with_offset(dir.path(), "sess-lp1", kst());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        translator,
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // W1 400ms close-settle: Open arrives with full sentence (with or without period), partial dispatched.
    driver
        .send_caption(sentence_rec(100, base, 1, "That makes a lot of sense.", Phase::Open).event);
    assert_eq!(spawner.pending_count(), 1);

    // 400ms later, sentence closes with matching text.
    clock.advance_ms(400);
    driver.send_caption(
        sentence_rec(500, base, 1, "That makes a lot of sense.", Phase::Closed).event,
    );
    assert_eq!(spawner.pending_count(), 2); // Partial (NOT cancelled) + Closed

    // Partial finishes BEFORE Closed.
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();

    let last = ui.entries().pop().expect("entry after pre-close partial");
    assert_eq!(
        last.translation.as_deref(),
        Some("중간 번역 먼저 도착"),
        "pre-close matching partial arriving before Closed must be displayed on UI"
    );
    assert_eq!(
        last.state,
        EntryState::Translating,
        "EntryState must remain Translating until Closed translation completes"
    );

    // History must NOT contain the partial translation.
    let hist = load_recent_history(dir.path(), 10);
    assert!(
        hist.entries.is_empty(),
        "partial must never be persisted to history"
    );
}

/// Acceptance 3b: Pre-close partial arriving AFTER Closed translation has already been applied
/// is dropped; also a shorter/older partial is still cancelled on Close (P6).
#[test]
fn late_partial_2_arriving_after_closed_is_dropped() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("닫힌 최종 번역");
    translator.push_ok("늦은 중간 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        translator,
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    driver.send_caption(sentence_rec(100, base, 1, "That makes a lot of sense", Phase::Open).event);
    clock.advance_ms(400);
    driver.send_caption(
        sentence_rec(500, base, 1, "That makes a lot of sense.", Phase::Closed).event,
    );

    // Closed finishes FIRST.
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // Pre-close Partial arrives AFTER Closed -> must be dropped!
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();

    let last = ui.entries().pop().expect("final entry");
    assert_eq!(last.translation.as_deref(), Some("닫힌 최종 번역"));
    assert_eq!(last.state, EntryState::Done);

    // Verify shorter/older partial is still cancelled when sentence closes with longer text (P6).
    clock.advance_ms(2_500);
    driver.send_caption(sentence_rec(3_000, base, 2, "This is only the start", Phase::Open).event);
    clock.advance_ms(200);
    driver.send_caption(
        sentence_rec(
            3_200,
            base,
            2,
            "This is only the start and much more came after.",
            Phase::Closed,
        )
        .event,
    );
    // Running the partial task now should see cancel=true and return Cancelled (not applied).
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();
    let s2_entries: Vec<_> = ui
        .entries()
        .into_iter()
        .filter(|e| e.id == SentenceId(2))
        .collect();
    assert!(
        s2_entries.iter().all(|e| e.translation.is_none()),
        "shorter partial must still be cancelled and never displayed"
    );
}

/// Acceptance 3c: When Closed arrives after pre-close partial was displayed, UI replaces it
/// with Closed (`Done`), persists Closed to history, and uses Closed (not partial) in context.
#[test]
fn late_partial_3_closed_replaces_preclose_partial_and_persists_history_and_context() {
    let dir = TempDir::new("lp-3");
    let base = parse_rfc3339_timestamp("2026-11-25T16:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("중간 번역");
    translator.push_ok("문맥 반영 닫힌 번역");
    translator.push_ok("둘째 문장 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let store = DataStore::with_offset(dir.path(), "sess-lp3", kst());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        translator.clone(),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Sentence 1: Open with full text -> Close 400ms later.
    driver.send_caption(
        sentence_rec(100, base, 1, "We should check memory usage", Phase::Open).event,
    );
    clock.advance_ms(400);
    driver.send_caption(
        sentence_rec(500, base, 1, "We should check memory usage.", Phase::Closed).event,
    );

    // Partial finishes first -> UI shows partial with Translating.
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();
    let mid = ui.entries().pop().expect("entry after partial");
    assert_eq!(mid.translation.as_deref(), Some("중간 번역"));
    assert_eq!(mid.state, EntryState::Translating);

    // Closed finishes second -> replaces UI with Closed + Done, writes history.
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();
    let after = ui.entries().pop().expect("entry after closed");
    assert_eq!(after.translation.as_deref(), Some("문맥 반영 닫힌 번역"));
    assert_eq!(after.state, EntryState::Done);

    // History has only the Closed translation.
    let hist = load_recent_history(dir.path(), 10);
    assert_eq!(hist.entries.len(), 1);
    assert_eq!(
        hist.entries[0].translation.as_deref(),
        Some("문맥 반영 닫힌 번역")
    );

    // Sentence 2 Closed request must receive Closed translation (not Partial) in context!
    clock.advance_ms(1_000);
    driver.send_caption(sentence_rec(1_500, base, 2, "Sounds great.", Phase::Closed).event);
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    let reqs = translator.requests();
    let s2_req = reqs
        .iter()
        .find(|r| r.id == SentenceId(2))
        .expect("sentence 2 request");
    assert_eq!(s2_req.context.len(), 1);
    assert_eq!(s2_req.context[0].translation, "문맥 반영 닫힌 번역");
}

type ScheduledBox = Box<dyn FnOnce() + Send + 'static>;
type ScheduledTaskMap = HashMap<u64, (WorkerKind, ScheduledBox)>;
type ReadyTask = (i64, WorkerKind, ScheduledBox);

/// Scheduled worker spawner for discrete-event latency simulation without real sleeping.
struct LatencyEventSpawner {
    clock: ManualClock,
    partial_latency_ms: u64,
    closed_latency_ms: u64,
    next_seq: AtomicU64,
    queue: Mutex<BinaryHeap<Reverse<(i64, u64)>>>,
    tasks: Mutex<ScheduledTaskMap>,
}

impl LatencyEventSpawner {
    fn new(clock: ManualClock, partial_latency_ms: u64, closed_latency_ms: u64) -> Self {
        Self {
            clock,
            partial_latency_ms,
            closed_latency_ms,
            next_seq: AtomicU64::new(1),
            queue: Mutex::new(BinaryHeap::new()),
            tasks: Mutex::new(HashMap::new()),
        }
    }

    fn next_ready_time(&self) -> Option<i64> {
        self.queue
            .lock()
            .expect("lock queue")
            .peek()
            .map(|Reverse((t, _))| *t)
    }

    fn pop_ready(&self, up_to_ms: i64) -> Option<ReadyTask> {
        let mut q = self.queue.lock().expect("lock queue");
        let Reverse((t, seq)) = *q.peek()?;
        if t > up_to_ms {
            return None;
        }
        q.pop();
        drop(q);
        let (kind, task) = self.tasks.lock().expect("lock tasks").remove(&seq)?;
        Some((t, kind, task))
    }
}

impl WorkerSpawner for LatencyEventSpawner {
    fn spawn(&self, kind: WorkerKind, task: Box<dyn FnOnce() + Send + 'static>) {
        let delay = match kind {
            WorkerKind::TranslatePartial => self.partial_latency_ms,
            WorkerKind::TranslateClosed => self.closed_latency_ms,
            WorkerKind::Reply | WorkerKind::Notes => 100,
        };
        let finish_at = self.clock.now().as_millis().saturating_add(delay as i64);
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        self.tasks
            .lock()
            .expect("lock tasks")
            .insert(seq, (kind, task));
        self.queue
            .lock()
            .expect("lock queue")
            .push(Reverse((finish_at, seq)));
    }
}

#[derive(Debug, Clone)]
struct SimCall {
    id: SentenceId,
    text: String,
    tag: String,
    cancelled: bool,
}

struct SimTranslator {
    calls: Mutex<Vec<SimCall>>,
}

impl SimTranslator {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<SimCall> {
        self.calls.lock().expect("lock calls").clone()
    }
}

impl Translator for SimTranslator {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let mut guard = self.calls.lock().expect("lock calls");
        let seq = guard.len() + 1;
        let tag = format!("[T#{seq}] {}", req.text);
        if cancel.is_cancelled() {
            guard.push(SimCall {
                id: req.id,
                text: req.text.clone(),
                tag,
                cancelled: true,
            });
            return Err(LlmError::Cancelled);
        }
        guard.push(SimCall {
            id: req.id,
            text: req.text.clone(),
            tag: tag.clone(),
            cancelled: false,
        });
        Ok(TranslateOutput {
            text: tag,
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 50,
                cached_input_tokens: 0,
                output_tokens: 20,
            },
            latency_ms: 800,
        })
    }
}

fn strip_punct(s: &str) -> &str {
    s.trim_end_matches(|c: char| matches!(c, '.' | '?' | '!' | ',') || c.is_whitespace())
        .trim_start()
}

/// Builds the 95-second synthetic scenario (18 sentences, 42 reopens: 28 same-text + 14 grown)
/// with W1's 400ms close-settle: each sentence reaches full text (with period) while Open,
/// holds 400ms, then emits Closed. Also includes tight inter-sentence transitions to measure
/// P4 partial-lane blocking time for the following sentence.
fn build_95s_close_settle_scenario(base: Timestamp) -> Vec<ReplayRecord> {
    let gaps_ms: [u64; 10] = [50, 150, 200, 250, 300, 300, 350, 500, 800, 1_300];
    let mut records = Vec::new();
    records.push(ready_rec(0));

    let mut t: u64 = 100;
    let mut reopen_idx: usize = 0;

    for s_idx in 0..18u64 {
        let id = s_idx + 1;
        let reopen_count = if s_idx < 6 { 3 } else { 2 }; // 6*3 + 12*2 = 42

        // Full sentence arrives while Open (W1 holds 400ms close-settle before emitting Closed).
        let mut stem = format!("Sentence {id} starts speaking right now");
        let full_text = format!("{stem}.");
        records.push(sentence_rec(t, base, id, &full_text, Phase::Open));
        t += 400; // W1 400ms close-settle
        records.push(sentence_rec(t, base, id, &full_text, Phase::Closed));

        for _ in 0..reopen_count {
            let gap = gaps_ms[reopen_idx % gaps_ms.len()];
            let grows = reopen_idx % 3 == 2; // 14/42 grow, 28/42 same-text
            reopen_idx += 1;

            t += gap;
            records.push(sentence_rec(t, base, id, &stem, Phase::Open));

            if grows {
                t += 2_100;
                stem.push_str(" and continues with more words");
                let grown_full = format!("{stem}.");
                // Full grown sentence appears Open, then settles 400ms later to Closed.
                records.push(sentence_rec(t, base, id, &grown_full, Phase::Open));
                t += 400;
                records.push(sentence_rec(t, base, id, &grown_full, Phase::Closed));
            } else {
                t += 300;
                let same_closed = format!("{stem}.");
                records.push(sentence_rec(t, base, id, &same_closed, Phase::Closed));
            }
        }

        // Next sentence starts 150ms after previous close (while pre-close partial may still be finishing!).
        t += 150;
    }

    assert_eq!(reopen_idx, 42);
    records
}

#[derive(Debug)]
struct CloseSettleMetrics {
    closed_requests: usize,
    partial_requests: usize,
    cancelled_partials: usize,
    dropped_ok_partials: usize,
    applied_preclose_partials: usize,
    close_to_first_visible_p50_ms: i64,
    close_to_first_visible_p95_ms: i64,
    p4_blocked_count: usize,
    p4_blocked_p50_ms: i64,
    p4_blocked_max_ms: i64,
}

fn percentile(sorted: &[i64], num: usize, den: usize) -> i64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * num) / den;
    sorted[idx]
}

fn observe_ui_entries(
    ui: &RecordingUiSink,
    seen_ui_len: &mut usize,
    now_ms: i64,
    tag_source: &HashMap<String, String>,
    first_visible_times: &mut HashMap<(SentenceId, String), i64>,
) {
    let entries = ui.entries();
    for e in &entries[*seen_ui_len..] {
        if let Some(ref tr) = e.translation {
            if let Some(src) = tag_source.get(tr) {
                let key = (e.id, strip_punct(src).to_string());
                first_visible_times.entry(key).or_insert(now_ms);
            }
        }
    }
    *seen_ui_len = entries.len();
}

fn run_close_settle_sim(partial_on: bool) -> CloseSettleMetrics {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let records = build_95s_close_settle_scenario(base);
    let clock = ManualClock::new(base);
    let spawner = Arc::new(LatencyEventSpawner::new(clock.clone(), 800, 900));
    let translator = Arc::new(SimTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: partial_on,
        partial_min_chars: 15,
        partial_interval_ms: 2_000,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        translator.clone(),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    let mut closed_requests = 0usize;
    let mut partial_requests = 0usize;
    let mut cancelled_partials = 0usize;
    let mut ok_partial_tags: Vec<(String, SentenceId, String, i64)> = Vec::new();
    let mut tag_source: HashMap<String, String> = HashMap::new();

    // Track each distinct closed sentence text's first Closed timestamp and first time a
    // translation for that matching full text became visible on UI.
    let mut close_times: HashMap<(SentenceId, String), i64> = HashMap::new();
    let mut first_visible_times: HashMap<(SentenceId, String), i64> = HashMap::new();
    let mut seen_ui_len = 0usize;

    // Track P4 blocking: when a brand-new sentence ID first arrives Open >= 15 chars,
    // record its arrival time; when its first Partial call is actually dispatched, record wait!
    let mut first_open_eligible_at: HashMap<SentenceId, i64> = HashMap::new();
    let mut first_partial_dispatched_at: HashMap<SentenceId, i64> = HashMap::new();

    #[allow(clippy::too_many_arguments)]
    fn run_ready_up_to(
        limit_ms: i64,
        driver: &mut PipelineDriver<LatencyEventSpawner>,
        clock: &ManualClock,
        spawner: &LatencyEventSpawner,
        translator: &SimTranslator,
        ui: &RecordingUiSink,
        seen_ui_len: &mut usize,
        closed_requests: &mut usize,
        partial_requests: &mut usize,
        cancelled_partials: &mut usize,
        ok_partial_tags: &mut Vec<(String, SentenceId, String, i64)>,
        tag_source: &mut HashMap<String, String>,
        first_visible_times: &mut HashMap<(SentenceId, String), i64>,
        first_partial_dispatched_at: &mut HashMap<SentenceId, i64>,
    ) {
        while let Some((finish_at, kind, task)) = spawner.pop_ready(limit_ms) {
            clock.set(Timestamp::from_millis(finish_at));
            let before_calls = translator.calls().len();
            task();
            let calls = translator.calls();
            if let Some(c) = calls.get(before_calls) {
                match kind {
                    WorkerKind::TranslateClosed => {
                        *closed_requests += 1;
                        tag_source.insert(c.tag.clone(), c.text.clone());
                    }
                    WorkerKind::TranslatePartial => {
                        *partial_requests += 1;
                        first_partial_dispatched_at
                            .entry(c.id)
                            .or_insert(finish_at - 800);
                        tag_source.insert(c.tag.clone(), c.text.clone());
                        if c.cancelled {
                            *cancelled_partials += 1;
                        } else {
                            ok_partial_tags.push((c.tag.clone(), c.id, c.text.clone(), finish_at));
                        }
                    }
                    WorkerKind::Reply | WorkerKind::Notes => {}
                }
            }
            driver.drain_inbox();
            observe_ui_entries(ui, seen_ui_len, finish_at, tag_source, first_visible_times);
        }
    }

    for rec in records {
        let ev_time = base.add_ms(rec.t_ms as i64).as_millis();
        run_ready_up_to(
            ev_time,
            &mut driver,
            &clock,
            &spawner,
            &translator,
            &ui,
            &mut seen_ui_len,
            &mut closed_requests,
            &mut partial_requests,
            &mut cancelled_partials,
            &mut ok_partial_tags,
            &mut tag_source,
            &mut first_visible_times,
            &mut first_partial_dispatched_at,
        );

        clock.set(Timestamp::from_millis(ev_time));
        if let CaptionEvent::Sentence(ref u) = rec.event {
            if u.phase == Phase::Open && u.text.chars().count() >= 15 {
                first_open_eligible_at.entry(u.id).or_insert(ev_time);
            }
            if u.phase == Phase::Closed {
                let key = (u.id, strip_punct(&u.text).to_string());
                close_times.entry(key).or_insert(ev_time);
            }
        }
        driver.send_caption(rec.event);
        observe_ui_entries(
            &ui,
            &mut seen_ui_len,
            ev_time,
            &tag_source,
            &mut first_visible_times,
        );
    }

    // Drain all remaining scheduled tasks after the last caption event.
    while let Some(next_t) = spawner.next_ready_time() {
        run_ready_up_to(
            next_t,
            &mut driver,
            &clock,
            &spawner,
            &translator,
            &ui,
            &mut seen_ui_len,
            &mut closed_requests,
            &mut partial_requests,
            &mut cancelled_partials,
            &mut ok_partial_tags,
            &mut tag_source,
            &mut first_visible_times,
            &mut first_partial_dispatched_at,
        );
    }

    let applied_tags: HashSet<String> = ui
        .entries()
        .into_iter()
        .filter_map(|e| e.translation)
        .collect();

    let mut dropped_ok_partials = 0usize;
    let mut applied_preclose_partials = 0usize;
    for (tag, id, src, finish_at) in &ok_partial_tags {
        if !applied_tags.contains(tag) {
            dropped_ok_partials += 1;
        } else if let Some(&closed_at) = close_times.get(&(*id, strip_punct(src).to_string())) {
            if *finish_at >= closed_at {
                applied_preclose_partials += 1;
            }
        }
    }

    let mut close_latencies: Vec<i64> = close_times
        .iter()
        .filter_map(|(k, &closed_at)| {
            let visible_at = *first_visible_times.get(k)?;
            Some((visible_at - closed_at).max(0))
        })
        .collect();
    close_latencies.sort_unstable();

    let mut p4_waits: Vec<i64> = Vec::new();
    for (id, &eligible_at) in &first_open_eligible_at {
        if let Some(&dispatched_at) = first_partial_dispatched_at.get(id) {
            let wait = (dispatched_at - eligible_at).max(0);
            if wait > 0 {
                p4_waits.push(wait);
            }
        }
    }
    p4_waits.sort_unstable();

    CloseSettleMetrics {
        closed_requests,
        partial_requests,
        cancelled_partials,
        dropped_ok_partials,
        applied_preclose_partials,
        close_to_first_visible_p50_ms: percentile(&close_latencies, 50, 100),
        close_to_first_visible_p95_ms: percentile(&close_latencies, 95, 100),
        p4_blocked_count: p4_waits.len(),
        p4_blocked_p50_ms: percentile(&p4_waits, 50, 100),
        p4_blocked_max_ms: p4_waits.last().copied().unwrap_or(0),
    }
}

#[test]
fn bench_95s_close_settle_late_partial_and_p4_blocking() {
    let on = run_close_settle_sim(true);
    let off = run_close_settle_sim(false);

    println!(
        "95s close-settle (partial=ON):  closed={}, partial={}, cancelled_partial={}, dropped_ok_partial={}, applied_preclose_partial={}, close->visible p50={}ms p95={}ms, p4_blocked={} (p50={}ms max={}ms)",
        on.closed_requests,
        on.partial_requests,
        on.cancelled_partials,
        on.dropped_ok_partials,
        on.applied_preclose_partials,
        on.close_to_first_visible_p50_ms,
        on.close_to_first_visible_p95_ms,
        on.p4_blocked_count,
        on.p4_blocked_p50_ms,
        on.p4_blocked_max_ms,
    );
    println!(
        "95s close-settle (partial=OFF): closed={}, partial={}, cancelled_partial={}, dropped_ok_partial={}, applied_preclose_partial={}, close->visible p50={}ms p95={}ms",
        off.closed_requests,
        off.partial_requests,
        off.cancelled_partials,
        off.dropped_ok_partials,
        off.applied_preclose_partials,
        off.close_to_first_visible_p50_ms,
        off.close_to_first_visible_p95_ms,
    );

    assert_eq!(on.closed_requests, 32);
    assert_eq!(off.closed_requests, 32);
    assert!(
        on.applied_preclose_partials > 0,
        "expected pre-close matching partials to be applied on UI"
    );
    assert!(
        on.close_to_first_visible_p50_ms < off.close_to_first_visible_p50_ms,
        "partial=ON should display full-sentence translation faster than partial=OFF after close"
    );
}

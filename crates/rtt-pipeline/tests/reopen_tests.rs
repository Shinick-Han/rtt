use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CancelToken, CaptionEvent, CaptionSource, Config, EntryState, LlmError, Phase, SentenceId,
    SentenceUpdate, SourceStatus, StopToken, Timestamp, TranslateOutput, TranslateRequest,
    Translator, Usage,
};
use rtt_pipeline::{InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver, WorkerKind};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplayRecord,
    ReplaySource,
};

static REOPEN_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = REOPEN_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-reopen-test-{prefix}-{}-{seq}",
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

#[test]
fn reopen_1_same_text_reclose_does_not_retranslate_closed() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("그거 말이 되네.");
    translator.push_ok("사실 그거 말이 되네.");
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        translator.clone(),
        Arc::clone(&ui),
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "That makes a lot of sense.", Phase::Closed),
        // Reopened 300ms later (trailing period dropped), then re-closed with identical text.
        sentence_rec(400, base, 1, "That makes a lot of sense", Phase::Open),
        sentence_rec(700, base, 1, "That makes a lot of sense.", Phase::Closed),
        // Reopened again, then re-closed with only surrounding whitespace difference.
        sentence_rec(1_000, base, 1, "That makes a lot of sense", Phase::Open),
        sentence_rec(
            1_300,
            base,
            1,
            "  That makes a lot of sense.  ",
            Phase::Closed,
        ),
    ];
    replay_into_driver(Arc::clone(&driver), records, clock.clone(), base);

    // Goal (a): Same-text re-close must NOT invoke Translator again, and must keep Done.
    assert_eq!(
        translator.call_count(),
        1,
        "same-text re-close must not re-request Closed translation"
    );
    let entries_before_change = ui.entries();
    let last_entry = entries_before_change.last().expect("at least one entry");
    assert_eq!(last_entry.state, EntryState::Done);
    assert_eq!(last_entry.translation.as_deref(), Some("그거 말이 되네."));

    // Goal (c): Once translated, translation must never revert to None/empty.
    let mut seen_non_empty = false;
    for e in &entries_before_change {
        if e.id == SentenceId(1) {
            if e.translation.as_deref().is_some_and(|t| !t.is_empty()) {
                seen_non_empty = true;
            } else if seen_non_empty {
                panic!("displayed translation reverted to empty: {e:?}");
            }
        }
    }

    // P7: When text genuinely changes and closes, it MUST re-translate.
    let follow_up = vec![
        sentence_rec(
            1_600,
            base,
            1,
            "That makes a lot of sense actually",
            Phase::Open,
        ),
        sentence_rec(
            2_000,
            base,
            1,
            "That makes a lot of sense actually.",
            Phase::Closed,
        ),
    ];
    replay_into_driver(driver, follow_up, clock, base);

    assert_eq!(
        translator.call_count(),
        2,
        "P7: genuinely changed text must still re-translate on Closed"
    );
    let final_entry = ui.entries().pop().expect("final entry");
    assert_eq!(final_entry.state, EntryState::Done);
    assert_eq!(
        final_entry.translation.as_deref(),
        Some("사실 그거 말이 되네.")
    );
}

#[test]
fn reopen_2_reopened_sentence_skips_punctuation_only_partial_and_applies_grown_partial() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("이건 첫 부분이야.");
    translator.push_ok("이건 첫 부분이고 계속 이어져");
    translator.push_ok("이건 첫 부분이고 계속 이어져.");
    let ui = Arc::new(RecordingUiSink::new());

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 15,
        partial_interval_ms: 2_000,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        translator.clone(),
        Arc::clone(&ui),
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    // Step 1: Close sentence -> translates via Closed.
    // Step 2: Reopen with only trailing punctuation/whitespace removed -> must NOT call partial.
    let phase1 = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "This is the first part.", Phase::Closed),
        sentence_rec(400, base, 1, "This is the first part", Phase::Open),
        sentence_rec(2_500, base, 1, "This is the first part, ", Phase::Open),
    ];
    replay_into_driver(Arc::clone(&driver), phase1, clock.clone(), base);

    assert_eq!(
        translator.call_count(),
        1,
        "reopening with only trailing punctuation/space difference must not trigger partial translation"
    );

    // Step 3: Sentence actually grows while reopened -> MUST call partial AND apply result to UI!
    let phase2 = vec![sentence_rec(
        2_600,
        base,
        1,
        "This is the first part and now it keeps going",
        Phase::Open,
    )];
    replay_into_driver(Arc::clone(&driver), phase2, clock.clone(), base);

    assert_eq!(
        translator.call_count(),
        2,
        "grown reopened sentence must trigger partial translation"
    );
    let latest_after_partial = ui.entries().pop().expect("ui entry after partial");
    assert_eq!(
        latest_after_partial.translation.as_deref(),
        Some("이건 첫 부분이고 계속 이어져"),
        "partial translation result for reopened grown sentence must be applied, not dropped"
    );

    // Step 4: Sentence closes with final text -> Closed translation runs and updates UI.
    let phase3 = vec![sentence_rec(
        3_200,
        base,
        1,
        "This is the first part and now it keeps going.",
        Phase::Closed,
    )];
    replay_into_driver(driver, phase3, clock, base);
    assert_eq!(translator.call_count(), 3);
    let latest_after_close = ui.entries().pop().expect("ui entry after close");
    assert_eq!(
        latest_after_close.translation.as_deref(),
        Some("이건 첫 부분이고 계속 이어져.")
    );
    assert_eq!(latest_after_close.state, EntryState::Done);
}

#[test]
fn reopen_3_history_persists_requested_source_text_not_later_reopened_latest_text() {
    let dir = TempDir::new("reopen-3-history");
    let base = parse_rfc3339_timestamp("2026-11-25T15:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("와, 진짜 빠르네.");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let store = DataStore::with_offset(dir.path(), "sess-reopen3", kst());

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        translator.clone(),
        Arc::clone(&ui),
        Some(store),
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(deps, Arc::clone(&spawner))));

    // Sentence closes with period -> Closed request dispatched (still in flight).
    // Before response arrives, sentence reopens without period (and even starts growing).
    let records = vec![
        ready_rec(0),
        sentence_rec(100, base, 1, "Well, that was fast.", Phase::Closed),
        sentence_rec(400, base, 1, "Well, that was fast", Phase::Open),
    ];
    replay_into_driver(Arc::clone(&driver), records, clock, base);

    assert_eq!(spawner.pending_count(), 1);
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.lock().expect("lock").drain_inbox();

    // Goal (d): History record must store the exact source text that was sent for translation
    // ("Well, that was fast."), NOT the later reopened latest_text ("Well, that was fast").
    let history = load_recent_history(dir.path(), 10);
    assert_eq!(history.entries.len(), 1);
    assert_eq!(history.entries[0].source, "Well, that was fast.");
    assert_eq!(
        history.entries[0].translation.as_deref(),
        Some("와, 진짜 빠르네.")
    );
}

#[derive(Debug, Clone)]
struct RecordedCall {
    seq_no: usize,
    id: SentenceId,
    text: String,
    is_closed: bool,
    tag: String,
    cancelled: bool,
}

struct TaggingTranslator {
    calls: Mutex<Vec<RecordedCall>>,
}

impl TaggingTranslator {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().expect("lock calls").clone()
    }
}

impl Translator for TaggingTranslator {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &CancelToken,
    ) -> Result<TranslateOutput, LlmError> {
        let is_closed = req.text.trim_end().ends_with(['.', '?', '!']);
        let mut guard = self.calls.lock().expect("lock calls");
        let seq_no = guard.len() + 1;
        let kind_prefix = if is_closed { "C" } else { "P" };
        let tag = format!("[{kind_prefix}#{seq_no}] {}", req.text);
        if cancel.is_cancelled() {
            guard.push(RecordedCall {
                seq_no,
                id: req.id,
                text: req.text.clone(),
                is_closed,
                tag,
                cancelled: true,
            });
            return Err(LlmError::Cancelled);
        }
        guard.push(RecordedCall {
            seq_no,
            id: req.id,
            text: req.text.clone(),
            is_closed,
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
            latency_ms: 10,
        })
    }
}

#[derive(Debug)]
struct ScenarioMetrics {
    closed_requests: usize,
    same_text_closed_rerequests: usize,
    partial_requests: usize,
    dropped_partial_total: usize,
    dropped_partial_while_open: usize,
    dropped_partial_after_close: usize,
    translation_cleared_count: usize,
}

/// Builds the 95-second synthetic scenario specified by the orchestrator:
/// - 18 sentences over ~95 seconds
/// - Total 42 "Closed -> 50~1,300ms later Open -> Closed" reopen cycles (6 sentences x 3 + 12 sentences x 2 = 42)
/// - 28/42 (2/3) reopen with punctuation dropped and re-close with the exact same text
/// - 14/42 (1/3) reopen, grow with additional words, and then close with the longer text
fn build_95s_reopen_scenario(base: Timestamp) -> Vec<ReplayRecord> {
    let gaps_ms: [u64; 10] = [50, 150, 200, 250, 300, 300, 350, 500, 800, 1_300];
    let mut records = Vec::new();
    records.push(ready_rec(0));

    let mut t: u64 = 100;
    let mut reopen_idx: usize = 0;

    for s_idx in 0..18u64 {
        let id = s_idx + 1;
        let reopen_count = if s_idx < 6 { 3 } else { 2 }; // 6*3 + 12*2 = 42

        // Initial open fragment then initial close.
        let mut stem = format!("Sentence {id} starts speaking right now");
        records.push(sentence_rec(t, base, id, &stem, Phase::Open));
        t += 400;
        let closed_text = format!("{stem}.");
        records.push(sentence_rec(t, base, id, &closed_text, Phase::Closed));

        for _ in 0..reopen_count {
            let gap = gaps_ms[reopen_idx % gaps_ms.len()];
            let grows = reopen_idx % 3 == 2; // 14 out of 42 grow (1/3), 28 out of 42 same text (2/3)
            reopen_idx += 1;

            // Reopen after 50..=1300ms (trailing period disappears).
            t += gap;
            records.push(sentence_rec(t, base, id, &stem, Phase::Open));

            if grows {
                // Sentence actually continues growing while Open, long enough to trigger partial (>2s since prior partial).
                t += 2_100;
                stem.push_str(" and continues with more words");
                records.push(sentence_rec(t, base, id, &stem, Phase::Open));
                t += 400;
                let grown_closed = format!("{stem}.");
                records.push(sentence_rec(t, base, id, &grown_closed, Phase::Closed));
            } else {
                // Re-closes shortly with the exact same text.
                t += 300;
                let same_closed = format!("{stem}.");
                records.push(sentence_rec(t, base, id, &same_closed, Phase::Closed));
            }
        }

        // Gap before next sentence; keeps total duration around ~95 seconds.
        t += 1_000;
    }

    assert_eq!(
        reopen_idx, 42,
        "scenario must have exactly 42 reopen cycles"
    );
    assert!(
        (80_000..=110_000).contains(&t),
        "scenario duration should be ~95s, got {t}ms"
    );
    records
}

fn run_95s_scenario(partial_on: bool) -> ScenarioMetrics {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let records = build_95s_reopen_scenario(base);
    let clock = ManualClock::new(base);
    let translator = Arc::new(TaggingTranslator::new());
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
        Arc::clone(&ui),
        None,
    );
    let driver = Arc::new(Mutex::new(PipelineDriver::new(
        deps,
        Arc::new(InlineSpawner),
    )));

    // Track each sentence's phase at the moment each call occurs by replaying record by record.
    let source =
        Box::new(ReplaySource::new(records, ReplayMode::Immediate).with_manual_clock(clock, base));
    let d = Arc::clone(&driver);
    let t_ref = Arc::clone(&translator);

    let phases = Arc::new(Mutex::new(HashMap::<SentenceId, Phase>::new()));
    let call_phases = Arc::new(Mutex::new(HashMap::<usize, Phase>::new()));
    let prev_count = Arc::new(Mutex::new(0usize));

    let p_clone = Arc::clone(&phases);
    let cp_clone = Arc::clone(&call_phases);
    let pc_clone = Arc::clone(&prev_count);

    source.run(
        Box::new(move |ev| {
            if let CaptionEvent::Sentence(ref u) = ev {
                p_clone.lock().expect("lock").insert(u.id, u.phase);
            }
            d.lock().expect("lock driver").send_caption(ev);
            let calls = t_ref.calls();
            let mut pc = pc_clone.lock().expect("lock");
            for c in &calls[*pc..] {
                let current_phase = p_clone
                    .lock()
                    .expect("lock")
                    .get(&c.id)
                    .copied()
                    .unwrap_or(Phase::Open);
                cp_clone
                    .lock()
                    .expect("lock")
                    .insert(c.seq_no, current_phase);
            }
            *pc = calls.len();
        }),
        StopToken::new(),
    );

    let calls = translator.calls();
    let entries = ui.entries();

    let applied_tags: HashSet<String> = entries
        .iter()
        .filter_map(|e| e.translation.clone())
        .collect();

    let mut closed_requests = 0usize;
    let mut same_text_closed_rerequests = 0usize;
    let mut last_closed_text_by_id: BTreeMap<SentenceId, String> = BTreeMap::new();
    let mut partial_requests = 0usize;
    let mut dropped_partial_total = 0usize;
    let mut dropped_partial_while_open = 0usize;
    let mut dropped_partial_after_close = 0usize;

    let cp_map = call_phases.lock().expect("lock");
    for call in &calls {
        if call.is_closed {
            closed_requests += 1;
            let trimmed = call.text.trim().to_string();
            if last_closed_text_by_id.get(&call.id) == Some(&trimmed) {
                same_text_closed_rerequests += 1;
            }
            last_closed_text_by_id.insert(call.id, trimmed);
        } else {
            partial_requests += 1;
            if !call.cancelled && !applied_tags.contains(&call.tag) {
                dropped_partial_total += 1;
                match cp_map.get(&call.seq_no).copied() {
                    Some(Phase::Closed) => dropped_partial_after_close += 1,
                    _ => dropped_partial_while_open += 1,
                }
            }
        }
    }

    let mut had_translation: HashSet<SentenceId> = HashSet::new();
    let mut translation_cleared_count = 0usize;
    for entry in &entries {
        let non_empty = entry
            .translation
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
        if non_empty {
            had_translation.insert(entry.id);
        } else if had_translation.contains(&entry.id) {
            translation_cleared_count += 1;
        }
    }

    ScenarioMetrics {
        closed_requests,
        same_text_closed_rerequests,
        partial_requests,
        dropped_partial_total,
        dropped_partial_while_open,
        dropped_partial_after_close,
        translation_cleared_count,
    }
}

#[test]
fn reopen_bench_95s_18_sentences_42_reopens() {
    let on = run_95s_scenario(true);
    let off = run_95s_scenario(false);

    println!(
        "95s scenario (partial=ON):  closed={}, same_text_closed_rereq={}, partial={}, dropped_partial={} (open={}, after_close={}), cleared={}",
        on.closed_requests,
        on.same_text_closed_rerequests,
        on.partial_requests,
        on.dropped_partial_total,
        on.dropped_partial_while_open,
        on.dropped_partial_after_close,
        on.translation_cleared_count,
    );
    println!(
        "95s scenario (partial=OFF): closed={}, same_text_closed_rereq={}, partial={}, dropped_partial={} (open={}, after_close={}), cleared={}",
        off.closed_requests,
        off.same_text_closed_rerequests,
        off.partial_requests,
        off.dropped_partial_total,
        off.dropped_partial_while_open,
        off.dropped_partial_after_close,
        off.translation_cleared_count,
    );

    // Acceptance assertions for the fixed state:
    assert_eq!(on.same_text_closed_rerequests, 0);
    assert_eq!(off.same_text_closed_rerequests, 0);
    assert_eq!(on.dropped_partial_while_open, 0);
    assert_eq!(off.dropped_partial_total, 0);
    assert_eq!(on.translation_cleared_count, 0);
    assert_eq!(off.translation_cleared_count, 0);
    // 18 initial closes + 14 genuinely grown re-closes = 32 Closed requests!
    assert_eq!(on.closed_requests, 32);
    assert_eq!(off.closed_requests, 32);
}

#[test]
fn reopen_2b_late_partial_after_reclose_is_still_dropped() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫 번역.");
    translator.push_ok("다시 닫힌 최종 번역.");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        translator.clone(),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // 1. Initial close + complete.
    driver.send_caption(sentence_rec(100, base, 1, "Initial sentence here.", Phase::Closed).event);
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // 2. Reopen and grow -> dispatches partial (seq 2).
    clock.advance_ms(400);
    driver.send_caption(
        sentence_rec(
            500,
            base,
            1,
            "Initial sentence here with extra words",
            Phase::Open,
        )
        .event,
    );
    assert_eq!(spawner.pending_count(), 1);

    // 3. Re-close before partial completes -> cancels partial (P6) and dispatches Closed (seq 3).
    clock.advance_ms(300);
    driver.send_caption(
        sentence_rec(
            800,
            base,
            1,
            "Initial sentence here with extra words.",
            Phase::Closed,
        )
        .event,
    );
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    // 4. Inject late Ok partial result for seq 2 after re-close -> must be dropped (P5).
    driver.send(rtt_pipeline::PipelineInput::TranslateResult {
        job_id: 2,
        sentence_id: SentenceId(1),
        seq: 2,
        kind: rtt_pipeline::TranslateKind::Partial,
        source_text: "Initial sentence here with extra words".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "늦게 도착한 중간 번역".to_string(),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 10,
                cached_input_tokens: 0,
                output_tokens: 5,
            },
            latency_ms: 50,
        }),
    });

    let last = ui.entries().pop().expect("last entry");
    assert_eq!(last.translation.as_deref(), Some("다시 닫힌 최종 번역."));
    assert_eq!(last.state, EntryState::Done);
}

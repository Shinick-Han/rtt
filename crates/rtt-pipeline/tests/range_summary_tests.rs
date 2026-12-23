//! Tests for ad-hoc time-range summary engine, streaming, superseding, isolation, and file save
//! (`docs/timeline-plan.md` section 2 R-1..R-7 & `docs/tasks/W1-timeline.md`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{
    BriefOutput, BriefRequest, CancelToken, CaptionEvent, Config, FixedAvailability,
    FixedLanguages, KeynoteOutput, KeynoteRequest, Lang, LanguageSettings, LlmError, NoteEvent,
    NoteSink, NoteTaker, NotesExport, NotesSettings, NullNoteSink, Phase, Price, RangeSummaryState,
    RangeSummaryView, SaveOutcome, SentenceId, SentenceUpdate, SharedNotesSettings, StopToken,
    SummaryOutput, SummaryRequest, SummaryState, Timestamp, UiCommand, UiUpdate, Usage,
    NOTES_MAX_TRANSCRIPT_CHARS,
};
use rtt_pipeline::{
    format_range_summary_title, InlineSpawner, ManualSpawner, PipelineAction, PipelineDeps,
    PipelineDriver, PipelineEngine, PipelineInput, EMPTY_RANGE_SUMMARY_MESSAGE,
    HISTORY_OFF_RANGE_SUMMARY_MESSAGE,
};
use rtt_store::{parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-range-summary-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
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

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, ms: u16) -> Timestamp {
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}+09:00");
    parse_rfc3339_timestamp(&raw).expect("valid RFC 3339 timestamp")
}

#[derive(Default)]
struct RecordingNoteSink {
    events: Mutex<Vec<NoteEvent>>,
}

impl RecordingNoteSink {
    fn events(&self) -> Vec<NoteEvent> {
        self.events.lock().expect("lock").clone()
    }
}

impl NoteSink for RecordingNoteSink {
    fn send(&self, event: NoteEvent) {
        self.events.lock().expect("lock").push(event);
    }
}

struct ScriptedSummary {
    deltas: Vec<String>,
    result: Result<SummaryOutput, LlmError>,
}

struct RecordingNoteTaker {
    summary_reqs: Mutex<Vec<SummaryRequest>>,
    scripts: Mutex<Vec<ScriptedSummary>>,
    default_md: String,
    default_model: String,
}

impl RecordingNoteTaker {
    fn new(md: &str, model: &str) -> Self {
        Self {
            summary_reqs: Mutex::new(Vec::new()),
            scripts: Mutex::new(Vec::new()),
            default_md: md.to_string(),
            default_model: model.to_string(),
        }
    }

    fn push_script(&self, deltas: Vec<&str>, result: Result<SummaryOutput, LlmError>) {
        self.scripts.lock().expect("lock").push(ScriptedSummary {
            deltas: deltas.into_iter().map(str::to_string).collect(),
            result,
        });
    }

    fn summary_reqs(&self) -> Vec<SummaryRequest> {
        self.summary_reqs.lock().expect("lock").clone()
    }
}

impl NoteTaker for RecordingNoteTaker {
    fn keynotes(
        &self,
        _req: &KeynoteRequest,
        _cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        Ok(KeynoteOutput {
            items: Vec::new(),
            usage: Usage::default(),
        })
    }

    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        self.summary_reqs.lock().expect("lock").push(req.clone());
        let next_script = {
            let mut scripts = self.scripts.lock().expect("lock");
            if scripts.is_empty() {
                None
            } else {
                Some(scripts.remove(0))
            }
        };
        if let Some(script) = next_script {
            for delta in script.deltas {
                if cancel.is_cancelled() {
                    return Err(LlmError::Cancelled);
                }
                on_delta(&delta);
            }
            if cancel.is_cancelled() {
                return Err(LlmError::Cancelled);
            }
            return script.result;
        }
        on_delta(&self.default_md);
        Ok(SummaryOutput {
            markdown: self.default_md.clone(),
            usage: Usage {
                model: self.default_model.clone(),
                input_tokens: 1_000,
                cached_input_tokens: 0,
                output_tokens: 200,
            },
        })
    }

    fn brief(&self, _req: &BriefRequest) -> Result<BriefOutput, LlmError> {
        Ok(BriefOutput::default())
    }
}

fn range_summary_updates(ui: &RecordingUiSink) -> Vec<RangeSummaryView> {
    ui.updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::RangeSummary(v) => Some(v),
            _ => None,
        })
        .collect()
}

fn save_results(ui: &RecordingUiSink) -> Vec<SaveOutcome> {
    ui.updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::SaveResult(o) => Some(o),
            _ => None,
        })
        .collect()
}

fn default_notes_settings() -> NotesSettings {
    NotesSettings {
        enabled: true,
        auto_summary: false,
        export: NotesExport::Off,
        review: false,
    }
}

fn make_config(history_enabled: bool) -> Config {
    let mut cfg = Config {
        history_enabled,
        notes_model: "gpt-5-mini".to_string(),
        ..Config::default()
    };
    cfg.prices.insert(
        "gpt-5-mini".to_string(),
        Price {
            input: 1.0,
            cached_input: 0.25,
            output: 2.0,
        },
    );
    cfg
}

struct TestDeps {
    config: Config,
    store: Option<DataStore>,
    clock: ManualClock,
    ui: Arc<RecordingUiSink>,
    target: Lang,
    note_taker: Arc<dyn NoteTaker>,
    note_sink: Arc<dyn NoteSink>,
    notes_settings: NotesSettings,
}

fn build_deps(opts: TestDeps) -> PipelineDeps {
    PipelineDeps {
        config: opts.config,
        store: opts.store,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui: opts.ui,
        clock: Arc::new(opts.clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(FixedLanguages(LanguageSettings {
            heard: None,
            target: opts.target,
        })),
        note_taker: opts.note_taker,
        note_sink: opts.note_sink,
        notes: SharedNotesSettings::new(opts.notes_settings),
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
fn w1_format_range_summary_title_covers_today_other_day_and_multiday() {
    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    // Same day as today.
    assert_eq!(
        format_range_summary_title(
            ts_kst(2026, 11, 29, 14, 2, 0, 0),
            ts_kst(2026, 11, 29, 14, 35, 0, 0),
            now,
            kst(),
        ),
        "Range 14:02\u{2013}14:35"
    );

    // Inverted bounds normalize.
    assert_eq!(
        format_range_summary_title(
            ts_kst(2026, 11, 29, 14, 35, 0, 0),
            ts_kst(2026, 11, 29, 14, 2, 0, 0),
            now,
            kst(),
        ),
        "Range 14:02\u{2013}14:35"
    );

    // Single day not equal to today.
    assert_eq!(
        format_range_summary_title(
            ts_kst(2026, 11, 28, 14, 2, 0, 0),
            ts_kst(2026, 11, 28, 14, 35, 0, 0),
            now,
            kst(),
        ),
        "Range Nov 28 14:02\u{2013}14:35"
    );

    // Spanning two dates.
    assert_eq!(
        format_range_summary_title(
            ts_kst(2026, 11, 28, 23, 40, 0, 0),
            ts_kst(2026, 11, 29, 0, 15, 0, 0),
            now,
            kst(),
        ),
        "Range Nov 28 23:40\u{2013}Nov 29 00:15"
    );
}

#[test]
fn w1_normal_range_streams_summary_records_cost_and_saves_markdown_file() {
    let dir = TempDir::new("normal_range");
    let saved_dir = dir.path().join("Saved");
    let store = DataStore::with_offset(dir.path(), "sess-1", kst()).with_saved_dir(&saved_dir);

    let t0 = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let t1 = ts_kst(2026, 11, 29, 14, 2, 0, 0);
    let t2 = ts_kst(2026, 11, 29, 14, 20, 0, 0);
    let t3 = ts_kst(2026, 11, 29, 14, 35, 0, 0);
    let t4 = ts_kst(2026, 11, 29, 14, 50, 0, 0);

    store
        .append_history(SentenceId(1), t0, "Before window", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), t1, "Agreed on timeline bar.", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(3), t2, "Range summary pops up.", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(4), t3, "Save to Documents RTT Saved.", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(5), t4, "After window", "", "m")
        .unwrap();

    let now = ts_kst(2026, 11, 29, 14, 36, 0, 0);
    let clock = ManualClock::new(now);
    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new("", "gpt-5-mini"));
    note_taker.push_script(
        vec!["## Decisions\n", "## Decisions\n- Ship timeline phase 1."],
        Ok(SummaryOutput {
            markdown: "## Decisions\n- Ship timeline phase 1.".to_string(),
            usage: Usage {
                model: "gpt-5-mini".to_string(),
                input_tokens: 2_000,
                cached_input_tokens: 0,
                output_tokens: 500,
            },
        }),
    );

    let deps = build_deps(TestDeps {
        config: make_config(true),
        store: Some(store),
        clock: clock.clone(),
        ui: Arc::clone(&ui),
        target: Lang::Ja,
        note_taker: Arc::clone(&note_taker) as Arc<dyn NoteTaker>,
        note_sink: Arc::new(NullNoteSink),
        notes_settings: default_notes_settings(),
    });

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Saving before any completed range summary returns SaveOutcome::Empty.
    driver.send_command(UiCommand::SaveRangeSummary);
    assert_eq!(save_results(&ui), vec![SaveOutcome::Empty]);

    // Request range summary for [t1, t3].
    driver.send_command(UiCommand::RequestRangeSummary { from: t1, to: t3 });

    // Verify SummaryRequest payload passed to NoteTaker::summarize.
    let reqs = note_taker.summary_reqs();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].title, "Range 14:02\u{2013}14:35");
    assert!(reqs[0].keynotes.is_empty());
    assert!(!reqs[0].truncated);
    assert_eq!(reqs[0].target, Lang::Ja);
    let texts: Vec<&str> = reqs[0].lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "Agreed on timeline bar.",
            "Range summary pops up.",
            "Save to Documents RTT Saved.",
        ]
    );

    // Verify UI update sequence: Loading -> Writing("") -> Writing(delta) -> Done.
    let updates = range_summary_updates(&ui);
    assert!(updates.len() >= 3, "updates: {updates:?}");
    assert_eq!(updates[0].title, "Range 14:02\u{2013}14:35");
    assert_eq!(updates[0].from, t1);
    assert_eq!(updates[0].to, t3);
    assert_eq!(updates[0].state, RangeSummaryState::Loading);
    assert!(updates
        .iter()
        .any(|u| matches!(&u.state, RangeSummaryState::Writing(s) if s.contains("Decisions"))));
    let last = updates.last().expect("final done update");
    assert_eq!(
        last.state,
        RangeSummaryState::Done {
            text: "## Decisions\n- Ship timeline phase 1.".to_string(),
            at: now,
        }
    );

    // Verify usage cost is accumulated into StatsSnapshot.
    clock.advance(Duration::from_secs(2));
    driver.tick();
    let stats = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("stats snapshot");
    // 2000 * $1/1M + 500 * $2/1M = $0.002 + $0.001 = $0.003
    assert!(
        (stats.today_usd - 0.003).abs() < 1e-6,
        "expected today_usd ~0.003, got {}",
        stats.today_usd
    );
    assert_eq!(stats.input_tokens, 2_000);
    assert_eq!(stats.output_tokens, 500);

    // Save completed range summary to Saved/Summary 2026-11-29 1402-1435.md.
    driver.send_command(UiCommand::SaveRangeSummary);
    let saves = save_results(&ui);
    assert_eq!(saves.len(), 2);
    let saved_path = match &saves[1] {
        SaveOutcome::Saved { path, lines } => {
            assert!(*lines >= 7);
            PathBuf::from(path)
        }
        other => panic!("expected Saved, got {other:?}"),
    };
    assert_eq!(
        saved_path,
        saved_dir.join("Summary 2026-11-29 1402-1435.md")
    );
    let content = fs::read_to_string(&saved_path).expect("read saved summary");
    assert!(content.contains("# Range 14:02\u{2013}14:35"), "{content}");
    assert!(
        content.contains("- Range: 2026-11-29 14:02\u{2013}14:35"),
        "{content}"
    );
    assert!(content.contains("- Created: 2026-11-29 14:36"), "{content}");
    assert!(content.contains("- Model: gpt-5-mini"), "{content}");
    assert!(
        content.contains("## Decisions\n- Ship timeline phase 1."),
        "{content}"
    );
}

#[test]
fn w1_history_off_and_empty_range_emit_exact_failure_messages() {
    let dir = TempDir::new("history_off_and_empty");
    let store = DataStore::with_offset(dir.path(), "sess-2", kst());
    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let from = ts_kst(2026, 11, 29, 14, 0, 0, 0);
    let to = ts_kst(2026, 11, 29, 14, 30, 0, 0);

    // 1. History disabled -> immediate failure with exact message, zero IO/LLM actions.
    let ui_off = Arc::new(RecordingUiSink::new());
    let mut engine_off = PipelineEngine::new(
        make_config(false),
        Arc::new(ManualClock::new(now)),
        Arc::clone(&ui_off) as Arc<dyn rtt_core::UiSink>,
        Some(store.clone()),
        kst(),
        true,
        Vec::new(),
    );
    engine_off.start();
    let actions = engine_off.handle(PipelineInput::Ui(UiCommand::RequestRangeSummary {
        from,
        to,
    }));
    assert!(actions.is_empty(), "history off must not emit actions");
    let updates_off = range_summary_updates(&ui_off);
    assert_eq!(updates_off.len(), 1);
    assert_eq!(
        updates_off[0].state,
        RangeSummaryState::Failed(HISTORY_OFF_RANGE_SUMMARY_MESSAGE.to_string())
    );
    assert_eq!(
        HISTORY_OFF_RANGE_SUMMARY_MESSAGE,
        "History is off. Nothing to summarize."
    );

    // 2. History enabled, empty range -> Loading, then exact empty-range failure, zero LLM calls.
    let ui_empty = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new("unused", "gpt-5-mini"));
    let deps = build_deps(TestDeps {
        config: make_config(true),
        store: Some(store),
        clock: ManualClock::new(now),
        ui: Arc::clone(&ui_empty),
        target: Lang::Ko,
        note_taker: Arc::clone(&note_taker) as Arc<dyn NoteTaker>,
        note_sink: Arc::new(NullNoteSink),
        notes_settings: default_notes_settings(),
    });

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_command(UiCommand::RequestRangeSummary { from, to });

    assert!(note_taker.summary_reqs().is_empty());
    let updates_empty = range_summary_updates(&ui_empty);
    assert_eq!(updates_empty.len(), 2);
    assert_eq!(updates_empty[0].state, RangeSummaryState::Loading);
    assert_eq!(
        updates_empty[1].state,
        RangeSummaryState::Failed(EMPTY_RANGE_SUMMARY_MESSAGE.to_string())
    );
    assert_eq!(
        EMPTY_RANGE_SUMMARY_MESSAGE,
        "No saved captions in this range."
    );
}

#[test]
fn w1_transcript_300k_char_cap_keeps_newest_lines_and_marks_truncated() {
    let dir = TempDir::new("char_cap");
    let store = DataStore::with_offset(dir.path(), "sess-cap", kst());
    let base = ts_kst(2026, 11, 29, 13, 0, 0, 0);

    // Four 100k-char lines = 400k chars (> NOTES_MAX_TRANSCRIPT_CHARS = 300k).
    // Expect newest 3 lines (300k chars) retained and oldest line dropped with truncated = true.
    let chunk_a = "A".repeat(100_000);
    let chunk_b = "B".repeat(100_000);
    let chunk_c = "C".repeat(100_000);
    let chunk_d = "D".repeat(100_000);

    for (idx, text) in [&chunk_a, &chunk_b, &chunk_c, &chunk_d].iter().enumerate() {
        store
            .append_history(
                SentenceId((idx + 1) as u64),
                base.add_ms((idx as i64) * 60_000),
                (*text).clone(),
                "",
                "m",
            )
            .unwrap();
    }

    let ui = Arc::new(RecordingUiSink::new());
    let note_taker = Arc::new(RecordingNoteTaker::new("## Truncated OK", "gpt-5-mini"));
    let deps = build_deps(TestDeps {
        config: make_config(true),
        store: Some(store),
        clock: ManualClock::new(base.add_ms(600_000)),
        ui: Arc::clone(&ui),
        target: Lang::Ko,
        note_taker: Arc::clone(&note_taker) as Arc<dyn NoteTaker>,
        note_sink: Arc::new(NullNoteSink),
        notes_settings: default_notes_settings(),
    });

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_command(UiCommand::RequestRangeSummary {
        from: base,
        to: base.add_ms(300_000),
    });

    let reqs = note_taker.summary_reqs();
    assert_eq!(reqs.len(), 1);
    let req = &reqs[0];
    assert!(req.truncated);
    assert!(req.keynotes.is_empty());
    assert_eq!(req.lines.len(), 3);
    assert!(req.lines[0].text.starts_with('B'));
    assert!(req.lines[1].text.starts_with('C'));
    assert!(req.lines[2].text.starts_with('D'));
    let total_chars: usize = req.lines.iter().map(|l| l.text.chars().count()).sum();
    assert_eq!(total_chars, NOTES_MAX_TRANSCRIPT_CHARS);
}

#[test]
fn w1_newer_request_discards_stale_load_and_summary_results_and_clear_live_preserves_range_summary()
{
    let dir = TempDir::new("supersede");
    let store = DataStore::with_offset(dir.path(), "sess-sup", kst());
    let t1 = ts_kst(2026, 11, 29, 10, 0, 0, 0);
    let t2 = ts_kst(2026, 11, 29, 10, 10, 0, 0);
    let t3 = ts_kst(2026, 11, 29, 11, 0, 0, 0);
    let t4 = ts_kst(2026, 11, 29, 11, 15, 0, 0);
    store
        .append_history(SentenceId(1), t1, "Morning standup", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), t3, "Architecture sync", "", "m")
        .unwrap();

    let now = ts_kst(2026, 11, 29, 11, 20, 0, 0);
    let clock = ManualClock::new(now);
    let ui = Arc::new(RecordingUiSink::new());
    let mut engine = PipelineEngine::new(
        make_config(true),
        Arc::new(clock.clone()),
        Arc::clone(&ui) as Arc<dyn rtt_core::UiSink>,
        Some(store.clone()),
        kst(),
        true,
        Vec::new(),
    );
    engine.start();

    // 1. Supersede while Loading: job 1 loads, job 2 arrives before job 1 finishes loading.
    let acts1 = engine.handle(PipelineInput::Ui(UiCommand::RequestRangeSummary {
        from: t1,
        to: t2,
    }));
    let job1 = match acts1.as_slice() {
        [PipelineAction::LoadRangeLines { job_id, .. }] => *job_id,
        other => panic!("expected LoadRangeLines, got {other:?}"),
    };

    let acts2 = engine.handle(PipelineInput::Ui(UiCommand::RequestRangeSummary {
        from: t3,
        to: t4,
    }));
    let job2 = match acts2.as_slice() {
        [PipelineAction::LoadRangeLines { job_id, .. }] => *job_id,
        other => panic!("expected LoadRangeLines, got {other:?}"),
    };
    assert_ne!(job1, job2);

    // Late RangeLinesLoaded for job1 must be discarded completely.
    let stale_entries = store.load_history_in_range(t1, t2).unwrap();
    let stale_acts = engine.handle(PipelineInput::RangeLinesLoaded {
        job_id: job1,
        result: Ok(stale_entries),
    });
    assert!(stale_acts.is_empty(), "stale load must not start LLM");

    // Job2 loads and enters Summarizing.
    let job2_entries = store.load_history_in_range(t3, t4).unwrap();
    let sum_acts2 = engine.handle(PipelineInput::RangeLinesLoaded {
        job_id: job2,
        result: Ok(job2_entries),
    });
    let cancel2 = match sum_acts2.as_slice() {
        [PipelineAction::StartRangeSummary { job_id, cancel, .. }] => {
            assert_eq!(*job_id, job2);
            cancel.clone()
        }
        other => panic!("expected StartRangeSummary, got {other:?}"),
    };
    assert!(!cancel2.is_cancelled());

    // Ctrl+L must NOT cancel or disturb active range summary (R-5).
    let _ = engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(10),
    }));
    assert!(!cancel2.is_cancelled());

    // 2. Supersede while Summarizing: job 3 arrives -> job 2 cancel token is cancelled.
    let acts3 = engine.handle(PipelineInput::Ui(UiCommand::RequestRangeSummary {
        from: t1,
        to: t4,
    }));
    assert!(
        cancel2.is_cancelled(),
        "superseding request must cancel active LLM token"
    );
    let job3 = match acts3.as_slice() {
        [PipelineAction::LoadRangeLines { job_id, .. }] => *job_id,
        other => panic!("expected LoadRangeLines, got {other:?}"),
    };

    // Late delta and result from job2 must be discarded (no UI update, no cost recorded).
    let count_before = range_summary_updates(&ui).len();
    let _ = engine.handle(PipelineInput::RangeSummaryDelta {
        job_id: job2,
        text: "STALE DELTA".to_string(),
    });
    let _ = engine.handle(PipelineInput::RangeSummaryResult {
        job_id: job2,
        outcome: Ok(SummaryOutput {
            markdown: "STALE RESULT".to_string(),
            usage: Usage {
                model: "gpt-5-mini".to_string(),
                input_tokens: 9_999,
                cached_input_tokens: 0,
                output_tokens: 9_999,
            },
        }),
    });
    assert_eq!(range_summary_updates(&ui).len(), count_before);

    // Finish job3 cleanly.
    let job3_entries = store.load_history_in_range(t1, t4).unwrap();
    let sum_acts3 = engine.handle(PipelineInput::RangeLinesLoaded {
        job_id: job3,
        result: Ok(job3_entries),
    });
    assert!(matches!(
        sum_acts3.as_slice(),
        [PipelineAction::StartRangeSummary { job_id, .. }] if *job_id == job3
    ));
    let _ = engine.handle(PipelineInput::RangeSummaryResult {
        job_id: job3,
        outcome: Ok(SummaryOutput {
            markdown: "## Fresh Summary\nOnly job3 survives.".to_string(),
            usage: Usage {
                model: "gpt-5-mini".to_string(),
                input_tokens: 500,
                cached_input_tokens: 0,
                output_tokens: 100,
            },
        }),
    });

    let updates = range_summary_updates(&ui);
    assert!(!updates.iter().any(|u| match &u.state {
        RangeSummaryState::Writing(s) | RangeSummaryState::Failed(s) => s.contains("STALE"),
        RangeSummaryState::Done { text, .. } => text.contains("STALE"),
        RangeSummaryState::Loading => false,
    }));
    assert_eq!(
        updates.last().unwrap().state,
        RangeSummaryState::Done {
            text: "## Fresh Summary\nOnly job3 survives.".to_string(),
            at: now,
        }
    );

    // Verify stale job2's 9_999 tokens were NOT counted in cost_meter.
    clock.advance(Duration::from_secs(2));
    let _ = engine.handle(PipelineInput::Tick);
    let stats = ui
        .updates()
        .into_iter()
        .rev()
        .find_map(|u| match u {
            UiUpdate::Stats(s) => Some(s),
            _ => None,
        })
        .expect("stats");
    assert_eq!(stats.input_tokens, 500);
    assert_eq!(stats.output_tokens, 100);
}

#[test]
fn w1_range_summary_is_isolated_from_notes_files_export_review_and_note_summary_state() {
    let dir = TempDir::new("notes_isolation");
    let saved_dir = dir.path().join("Saved");
    let store = DataStore::with_offset(dir.path(), "sess-iso", kst()).with_saved_dir(&saved_dir);

    let t1 = ts_kst(2026, 11, 29, 14, 2, 0, 0);
    let t2 = ts_kst(2026, 11, 29, 14, 10, 0, 0);
    store
        .append_history(SentenceId(1), t1, "Discussed Q4 milestones.", "", "m")
        .unwrap();
    store
        .append_history(SentenceId(2), t2, "Reviewed open risks.", "", "m")
        .unwrap();

    let now = ts_kst(2026, 11, 29, 14, 15, 0, 0);
    let clock = ManualClock::new(now);
    let ui = Arc::new(RecordingUiSink::new());
    let note_sink = Arc::new(RecordingNoteSink::default());
    let note_taker = Arc::new(RecordingNoteTaker::new(
        "## Ad-hoc Range\n- Separate from note.",
        "gpt-5-mini",
    ));

    let spawner = Arc::new(ManualSpawner::default());
    let deps = build_deps(TestDeps {
        config: make_config(true),
        store: Some(store),
        clock,
        ui: Arc::clone(&ui),
        target: Lang::Ko,
        note_taker: Arc::clone(&note_taker) as Arc<dyn NoteTaker>,
        note_sink: Arc::clone(&note_sink) as Arc<dyn NoteSink>,
        notes_settings: NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Obsidian {
                vault: "MyVault".to_string(),
                vault_name: "MyVault".to_string(),
                folder: "RTT".to_string(),
            },
            review: true,
        },
    });

    let mut driver = PipelineDriver::new(deps, Arc::clone(&spawner));

    // Feed a live closed sentence so an active note exists in NotesManager.
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(10),
        text: "Live sentence in active note.".to_string(),
        phase: Phase::Closed,
        at: now,
    }));
    while spawner.run_all() > 0 {
        driver.drain_inbox();
    }

    // Snapshot note sink events and UI note updates BEFORE running range summary.
    let note_events_before = note_sink.events().len();
    let ui_before = ui.updates().len();

    // Run full range summary + save.
    driver.send_command(UiCommand::RequestRangeSummary { from: t1, to: t2 });
    while spawner.run_all() > 0 {
        driver.drain_inbox();
    }
    driver.send_command(UiCommand::SaveRangeSummary);
    while spawner.run_all() > 0 {
        driver.drain_inbox();
    }

    // 1. Zero NoteEvents emitted (no note files, no export, no brief).
    assert_eq!(
        note_sink.events().len(),
        note_events_before,
        "range summary must never emit NoteEvents: {:?}",
        note_sink.events()
    );
    assert!(
        !dir.path().join("notes").exists(),
        "range summary must not create note files"
    );

    // 2. Zero UiUpdate::Notes / NotesExport / NotesReview emitted during range summary.
    let all_updates = ui.updates();
    let new_updates = &all_updates[ui_before..];
    assert!(
        !new_updates.iter().any(|u| matches!(
            u,
            UiUpdate::Notes(_) | UiUpdate::NotesExport(_) | UiUpdate::NotesReview { .. }
        )),
        "range summary must not touch Notes UI updates: {new_updates:?}"
    );
    assert!(new_updates.iter().any(|u| matches!(
        u,
        UiUpdate::RangeSummary(RangeSummaryView {
            state: RangeSummaryState::Done { .. },
            ..
        })
    )));
    assert!(new_updates
        .iter()
        .any(|u| matches!(u, UiUpdate::SaveResult(SaveOutcome::Saved { .. }))));

    // 3. Normal F8 note summary still works independently afterward and transitions Notes summary to Done.
    driver.send_command(UiCommand::RequestSummary);
    while spawner.run_all() > 0 {
        driver.drain_inbox();
    }
    let notes_done = ui.updates().into_iter().any(|u| {
        matches!(
            u,
            UiUpdate::Notes(ref view) if matches!(view.summary, SummaryState::Done { .. })
        )
    });
    assert!(
        notes_done,
        "normal F8 note summary path must remain fully functional"
    );
}

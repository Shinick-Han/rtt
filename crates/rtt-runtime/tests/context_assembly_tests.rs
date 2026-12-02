//! M1-T5: `glossary.json` and `context_hint` assembly wiring (`docs/m1-context-plan.md` M1-C5).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtt_core::{
    CaptionEvent, CaptionSource, FixedAvailability, GlossaryEntry, Phase, PromptContext,
    SentenceId, SentenceUpdate, SourceStatus, Timestamp, UiCommand,
};
use rtt_llm::{KeySource, MemoryKeyStore};
use rtt_runtime::assembly::{prepare_assembly, AssembledRuntime};
use rtt_runtime::SharedEngineGate;
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplayRecord,
    ReplaySource,
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_ctx_assembly_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn once_replay_factory(
    records: Vec<ReplayRecord>,
) -> Box<dyn Fn() -> Box<dyn CaptionSource> + Send> {
    let slot = Arc::new(Mutex::new(Some(records)));
    Box::new(move || {
        let batch = slot
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_default();
        Box::new(ReplaySource::new(batch, ReplayMode::Immediate))
    })
}

#[test]
fn prepare_assembly_feeds_glossary_and_in_memory_topic_into_translation_requests() {
    let data_dir = unique_temp_dir("glossary_topic");
    let config_raw = r#"{"partial_translation": false, "context_hint": "Weekly sync"}"#;
    fs::write(data_dir.join("config.json"), config_raw).expect("write config.json");
    fs::write(
        data_dir.join("glossary.json"),
        "\u{feff}[\"Stackbite\", {\"term\": \"RTT\", \"aliases\": [\"are tee tee\"]}, 42]",
    )
    .expect("write glossary.json");

    let mut prepared = prepare_assembly(&data_dir, &MemoryKeyStore::new(), KeySource::Missing);
    let expected_glossary = vec![
        GlossaryEntry {
            term: "Stackbite".to_string(),
            aliases: Vec::new(),
            note: None,
        },
        GlossaryEntry {
            term: "RTT".to_string(),
            aliases: vec!["are tee tee".to_string()],
            note: None,
        },
    ];
    assert_eq!(prepared.assembly.config.context_hint, "Weekly sync");
    assert_eq!(prepared.assembly.glossary, expected_glossary);
    assert!(
        prepared
            .assembly
            .startup_notices
            .iter()
            .any(|n| n.contains("glossary.json entry #3")),
        "malformed glossary entry notice expected: {:?}",
        prepared.assembly.startup_notices
    );

    // `rtt --topic` replaces context_hint in memory only.
    prepared.assembly.config.context_hint = "Launch review".to_string();
    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("ok");
    prepared.assembly.translator = translator.clone();
    prepared.assembly.reply_suggester = Arc::new(FakeReplySuggester::new());
    prepared.assembly.llm_available = Arc::new(FixedAvailability(true));
    prepared.assembly.clock = Arc::new(ManualClock::new(base_ts));
    let ui = Arc::new(RecordingUiSink::new());
    let records = vec![
        ReplayRecord {
            t_ms: 0,
            event: CaptionEvent::Status(SourceStatus::Ready),
        },
        ReplayRecord {
            t_ms: 10,
            event: CaptionEvent::Sentence(SentenceUpdate {
                id: SentenceId(1),
                text: "Stack byte ships on Friday.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10),
            }),
        },
    ];

    let (runtime, cmd_sink) = AssembledRuntime::start_gated_with_prices(
        prepared.assembly,
        once_replay_factory(records),
        ui.clone(),
        Arc::new(SharedEngineGate::default()),
        prepared.shared_prices,
    )
    .expect("start assembled runtime");
    assert!(wait_until(Duration::from_secs(3), || {
        translator.call_count() >= 1
    }));
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let _ = runtime.shutdown();

    assert_eq!(
        translator.requests()[0].prompt_context,
        Some(PromptContext {
            topic: Some("Launch review".to_string()),
            notes: Vec::new(),
            glossary: expected_glossary,
            background: Vec::new(),
        })
    );
    assert!(ui
        .notices()
        .iter()
        .any(|n| n.contains("glossary.json entry #3")));
    assert_eq!(
        fs::read_to_string(data_dir.join("config.json")).expect("read config.json"),
        config_raw
    );

    let _ = fs::remove_dir_all(&data_dir);
}

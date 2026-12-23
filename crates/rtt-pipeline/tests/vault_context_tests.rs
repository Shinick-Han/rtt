//! M2-T5: background vault context scheduling and query extraction
//! (`docs/m2-obsidian-rag-plan.md` M2-C5).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, ComposeId, Config, FixedAvailability, FixedLanguages, GlossaryEntry,
    LanguageSettings, NotesExport, NotesSettings, NullNoteSink, NullNoteTaker, Phase,
    PromptContext, SentenceId, SentenceUpdate, SharedNotesSettings, StopToken, Timestamp,
    UiCommand, VaultContextSource, VaultGlossaryLoad,
};
use rtt_pipeline::{
    extract_query_terms, merge_prompt_glossary, ManualSpawner, PipelineAction, PipelineDeps,
    PipelineDriver, PipelineEngine, PipelineInput, WorkerKind, VAULT_MAX_QUERY_TERMS,
    VAULT_PROMPT_GLOSSARY_CAP, VAULT_REFRESH_COOLDOWN_MS,
};
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

fn entry(term: &str, aliases: &[&str]) -> GlossaryEntry {
    GlossaryEntry {
        term: term.to_string(),
        aliases: aliases.iter().map(|a| (*a).to_string()).collect(),
        note: None,
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn terms_of(glossary: &[GlossaryEntry]) -> Vec<&str> {
    glossary.iter().map(|e| e.term.as_str()).collect()
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

fn t0() -> Timestamp {
    Timestamp::from_millis(1_796_000_000_000)
}

fn sentence(id: u64, text: &str, phase: Phase, at: Timestamp) -> CaptionEvent {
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
        at,
    })
}

// ---------------------------------------------------------------------------------------------
// extract_query_terms / merge_prompt_glossary
// ---------------------------------------------------------------------------------------------

#[test]
fn known_terms_match_canonically_through_korean_particles() {
    let known = [
        entry("Stackbite", &["스택바이트", "stack byte"]),
        entry("로드맵", &[]),
        entry("Go", &[]),
    ];
    let terms = extract_query_terms(
        None,
        &strings(&["스택바이트를 금요일 배포"]),
        &strings(&["we are going over the 로드맵은 now, STACKBITE included"]),
        &known,
    );
    // Aliases resolve to the canonical term; the alias word and the all-caps repeat are not
    // re-added, and `Go` does not match inside `going`.
    assert_eq!(terms, ["Stackbite", "로드맵", "금요일"]);
}

#[test]
fn korean_words_drop_trailing_particles_and_fillers() {
    let terms = extract_query_terms(
        None,
        &[],
        &strings(&["우리가 회의에서 마이그레이션까지 정리"]),
        &[],
    );
    assert_eq!(terms, ["회의", "마이그레이션", "정리"]);

    // A one-syllable stem keeps its last syllable: `회의` stays `회의`.
    let terms = extract_query_terms(None, &[], &strings(&["회의 데이터를"]), &[]);
    assert_eq!(terms, ["회의", "데이터"]);
}

#[test]
fn lowercase_tech_words_of_four_or_more_letters_are_used() {
    let terms = extract_query_terms(
        None,
        &[],
        &strings(&["the kubernetes cluster and aws"]),
        &[],
    );
    assert_eq!(terms, ["kubernetes", "cluster"]);
}

#[test]
fn proper_nouns_and_topic_words_come_before_lowercase_words_and_cap_at_three() {
    let captions = strings(&["Sounds like the deployment moved to OpenAI and GPT-5 with Alice"]);
    let terms = extract_query_terms(None, &[], &captions, &[]);
    assert_eq!(terms, ["OpenAI", "GPT-5", "Alice"]);
    assert_eq!(terms.len(), VAULT_MAX_QUERY_TERMS);

    let terms = extract_query_terms(
        Some("budget review"),
        &[],
        &strings(&["OpenAI pricing"]),
        &[],
    );
    assert_eq!(terms, ["budget", "review", "OpenAI"]);

    // Topic first, then the newest notes, then the newest captions.
    let terms = extract_query_terms(
        Some("Roadmap"),
        &strings(&["Old note about Zephyr", "New note about Hermes"]),
        &strings(&["We met Apollo"]),
        &[],
    );
    assert_eq!(terms, ["Roadmap", "Hermes", "Zephyr"]);
}

#[test]
fn merge_keeps_manual_first_promotes_session_matches_and_caps_vault_additions() {
    let manual = vec![entry("Stackbite", &["stack byte"]), entry("RTT", &[])];
    let mut vault = vec![entry("stackbite", &[]), entry("Hub Note", &[])];
    vault.extend((1..=20).map(|i| entry(&format!("Project {i:02}"), &[])));
    vault.push(entry("Grafana", &["그라파나"]));

    let merged = merge_prompt_glossary(&manual, &vault, "그라파나 대시보드 and project 18 status");

    assert_eq!(merged[..2], manual[..]);
    let mut expected = vec!["Stackbite", "RTT", "Project 18", "Grafana", "Hub Note"];
    let fill: Vec<String> = (1..=12).map(|i| format!("Project {i:02}")).collect();
    expected.extend(fill.iter().map(String::as_str));
    assert_eq!(terms_of(&merged), expected);
    assert_eq!(merged.len(), manual.len() + VAULT_PROMPT_GLOSSARY_CAP);

    assert_eq!(merge_prompt_glossary(&manual, &[], "anything"), manual);
}

// ---------------------------------------------------------------------------------------------
// Engine scheduling
// ---------------------------------------------------------------------------------------------

struct FakeVault {
    load: VaultGlossaryLoad,
    loads: AtomicUsize,
    searches: Mutex<Vec<Vec<String>>>,
}

impl FakeVault {
    fn new(entries: Vec<GlossaryEntry>, notice: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            load: VaultGlossaryLoad {
                entries,
                notice: notice.map(str::to_string),
            },
            loads: AtomicUsize::new(0),
            searches: Mutex::new(Vec::new()),
        })
    }

    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }

    fn searches(&self) -> Vec<Vec<String>> {
        self.searches.lock().expect("searches lock").clone()
    }
}

impl VaultContextSource for FakeVault {
    fn load_glossary(&self) -> VaultGlossaryLoad {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.load.clone()
    }

    fn search_background(&self, terms: &[String]) -> Vec<String> {
        self.searches
            .lock()
            .expect("searches lock")
            .push(terms.to_vec());
        vec![format!("[Vault] {}", terms.join(" / "))]
    }
}

struct Harness {
    driver: PipelineDriver<ManualSpawner>,
    spawner: Arc<ManualSpawner>,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
}

fn start(topic: &str, manual: Vec<GlossaryEntry>, vault: Option<Arc<FakeVault>>) -> Harness {
    let clock = ManualClock::new(t0());
    let spawner = Arc::new(ManualSpawner::new());
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = PipelineDeps {
        config: Config {
            context_hint: topic.to_string(),
            partial_translation: true,
            ..Config::default()
        },
        store: None,
        translator: translator.clone(),
        reply_suggester: reply.clone(),
        ui: ui.clone(),
        clock: Arc::new(clock.clone()),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit: 0,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: Arc::new(NullNoteTaker),
        note_sink: Arc::new(NullNoteSink),
        notes: SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: manual,
        vault_context: vault.map(|v| v as Arc<dyn VaultContextSource>),
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    };
    Harness {
        driver: PipelineDriver::new(deps, spawner.clone()),
        spawner,
        clock,
        translator,
        reply,
        ui,
    }
}

impl Harness {
    /// Runs every queued I/O (vault) task, then feeds their results to the engine.
    fn run_io(&mut self) -> usize {
        let mut ran = 0;
        while self.spawner.run_next_io() {
            ran += 1;
        }
        self.driver.drain_inbox();
        ran
    }

    fn caption(&mut self, id: u64, text: &str, phase: Phase) {
        let at = self.clock.current();
        self.driver.send_caption(sentence(id, text, phase, at));
    }

    fn run_lane(&mut self, kind: WorkerKind) {
        assert!(self.spawner.run_next_of(kind), "{kind:?} task queued");
        self.driver.drain_inbox();
    }

    fn last_translate_context(&self) -> Option<PromptContext> {
        let requests = self.translator.requests();
        requests
            .last()
            .expect("translate request")
            .prompt_context
            .clone()
    }

    fn partial_ctx(&mut self, id: u64, text: &str) -> Option<PromptContext> {
        self.caption(id, text, Phase::Open);
        self.run_lane(WorkerKind::TranslatePartial);
        self.last_translate_context()
    }

    fn closed_ctx(&mut self, id: u64, text: &str) -> Option<PromptContext> {
        self.caption(id, text, Phase::Closed);
        self.run_lane(WorkerKind::TranslateClosed);
        self.last_translate_context()
    }

    fn reply_ctx(&mut self) -> Option<PromptContext> {
        self.driver.send_command(UiCommand::RequestReply);
        self.run_lane(WorkerKind::Reply);
        let requests = self.reply.requests();
        requests
            .last()
            .expect("reply request")
            .prompt_context
            .clone()
    }

    fn say_ctx(&mut self, id: u64, text: &str) -> Option<PromptContext> {
        self.driver.send_command(UiCommand::Compose {
            id: ComposeId(id),
            text: text.to_string(),
        });
        assert!(self.spawner.run_next_compose(), "compose task queued");
        self.driver.drain_inbox();
        let requests = self.translator.compose_requests();
        requests
            .last()
            .expect("compose request")
            .prompt_context
            .clone()
    }

    fn memo(&mut self, text: &str) {
        let at = self.clock.current();
        self.driver.send_command(UiCommand::AddMemo {
            at,
            text: text.to_string(),
        });
    }
}

#[test]
fn disabled_vault_context_emits_no_vault_actions() {
    let clock = Arc::new(ManualClock::new(t0()));
    let manual = vec![entry("Stackbite", &[])];
    let mut engine = PipelineEngine::new(
        Config {
            context_hint: "RTT roadmap".to_string(),
            ..Config::default()
        },
        clock.clone(),
        Arc::new(RecordingUiSink::new()),
        None,
        kst(),
        true,
        Vec::new(),
    )
    .with_glossary(manual.clone())
    .with_vault_context_enabled(false);
    engine.start();

    let mut actions = engine.handle(PipelineInput::Tick);
    actions.extend(engine.handle(PipelineInput::Caption(sentence(
        1,
        "We moved Kubernetes to Grafana.",
        Phase::Closed,
        clock.current(),
    ))));
    clock.advance_ms(60_000);
    actions.extend(engine.handle(PipelineInput::Tick));
    actions.extend(engine.handle(PipelineInput::Ui(UiCommand::ClearLive {
        keep_from: SentenceId(2),
    })));
    actions.extend(engine.handle(PipelineInput::Tick));

    assert!(!actions.iter().any(|a| matches!(
        a,
        PipelineAction::LoadVaultGlossary | PipelineAction::SearchVaultContext { .. }
    )));
    let ctx = actions
        .iter()
        .find_map(|a| match a {
            PipelineAction::StartTranslate { request, .. } => Some(request.prompt_context.clone()),
            _ => None,
        })
        .expect("closed translation dispatched");
    assert_eq!(
        ctx,
        Some(PromptContext {
            topic: Some("RTT roadmap".to_string()),
            glossary: manual,
            ..PromptContext::default()
        })
    );
}

#[test]
fn startup_loads_glossary_once_warms_up_and_feeds_every_live_request() {
    let vault = FakeVault::new(
        vec![
            entry("RTT Roadmap", &["로드맵"]),
            entry("Hub Note", &[]),
            entry("Grafana", &[]),
        ],
        None,
    );
    let mut h = start(
        "RTT roadmap review",
        vec![entry("Stackbite", &[])],
        Some(vault.clone()),
    );

    // The first input requests the glossary on the I/O lane; nothing blocks the pipeline.
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 1);
    assert_eq!(h.run_io(), 1);
    assert_eq!(vault.loads(), 1);
    // The topic triggers a warm-up search as soon as the glossary is in.
    assert_eq!(h.run_io(), 1);
    assert_eq!(vault.searches(), [strings(&["RTT Roadmap", "review"])]);

    let background = strings(&["[Vault] RTT Roadmap / review"]);
    let partial = h.partial_ctx(1, "the grafana board shows latency");
    let closed = h.closed_ctx(1, "the grafana board shows latency.");
    let reply = h.reply_ctx();
    let say = h.say_ctx(1, "Ship it today");
    for ctx in [partial, closed, reply, say] {
        let ctx = ctx.expect("prompt context");
        assert_eq!(ctx.topic.as_deref(), Some("RTT roadmap review"));
        // Manual first, then vault entries seen in this session, then the rest.
        assert_eq!(
            terms_of(&ctx.glossary),
            ["Stackbite", "RTT Roadmap", "Grafana", "Hub Note"]
        );
        assert_eq!(ctx.background, background);
    }

    for _ in 0..3 {
        h.clock.advance_ms(20_000);
        h.driver.tick();
        h.run_io();
    }
    assert_eq!(vault.loads(), 1);
}

#[test]
fn startup_notice_is_forwarded_and_the_session_stays_m1_only() {
    let notice = "Could not load Obsidian context for 'Work': vault_not_found";
    let vault = FakeVault::new(Vec::new(), Some(notice));
    let mut h = start("RTT roadmap", Vec::new(), Some(vault.clone()));

    h.driver.tick();
    assert_eq!(h.run_io(), 1);
    assert!(h.ui.notices().iter().any(|n| n == notice));

    h.clock.advance_ms(20_000);
    let ctx = h.closed_ctx(1, "We moved Kubernetes.");
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 0);
    assert!(vault.searches().is_empty());
    assert_eq!(vault.loads(), 1);
    assert_eq!(
        ctx,
        Some(PromptContext {
            topic: Some("RTT roadmap".to_string()),
            ..PromptContext::default()
        })
    );
}

#[test]
fn cooldown_and_query_key_debounce_limit_searches() {
    let vault = FakeVault::new(Vec::new(), None);
    let mut h = start("RTT roadmap", Vec::new(), Some(vault.clone()));
    h.driver.tick();
    h.run_io();
    h.run_io();
    assert_eq!(vault.searches(), [strings(&["RTT", "roadmap"])]);

    // A new term 1s later waits for the 10s cooldown.
    h.clock.advance_ms(1_000);
    h.closed_ctx(1, "We moved Kubernetes yesterday.");
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 0);
    h.clock
        .advance_ms(i64::try_from(VAULT_REFRESH_COOLDOWN_MS).expect("ms") - 1_001);
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 0);
    h.clock.advance_ms(1);
    h.driver.tick();
    assert_eq!(h.run_io(), 1);
    assert_eq!(
        vault.searches()[1],
        strings(&["RTT", "roadmap", "Kubernetes"])
    );

    // Same query: no repeat search, however long the session goes on.
    h.clock.advance_ms(30_000);
    h.closed_ctx(2, "ok, thanks.");
    h.driver.tick();
    h.clock.advance_ms(30_000);
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 0);
    assert_eq!(vault.searches().len(), 2);

    // A memo with a new name changes the query.
    h.memo("Budget owner is Dana");
    h.driver.tick();
    assert_eq!(h.run_io(), 1);
    assert_eq!(vault.searches()[2], strings(&["RTT", "roadmap", "Dana"]));
}

#[test]
fn single_flight_and_clear_live_drop_stale_results_but_keep_vault_glossary() {
    let vault = FakeVault::new(
        vec![entry("Agent Knowledge", &[]), entry("Hub Note", &[])],
        None,
    );
    let mut h = start("", Vec::new(), Some(vault.clone()));
    h.driver.tick();
    h.run_io();
    // No topic, notes, or captions yet: no warm-up search.
    assert_eq!(h.spawner.pending_io_count(), 0);

    h.closed_ctx(1, "We moved Kubernetes to Agent Knowledge.");
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 1);

    // A new signal past the cooldown waits while the first search is still running.
    h.clock.advance_ms(11_000);
    h.closed_ctx(2, "Then the Grafana dashboards broke.");
    h.driver.tick();
    assert_eq!(h.spawner.pending_io_count(), 1);

    // Ctrl+L while the search is in flight: its result arrives late and is dropped.
    h.driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(3),
    });
    assert_eq!(h.run_io(), 1);
    assert_eq!(
        vault.searches(),
        [strings(&["Agent Knowledge", "Kubernetes", "moved"])]
    );
    let ctx = h
        .closed_ctx(3, "We switched to Grafana alerts.")
        .expect("vault glossary keeps the context");
    assert!(ctx.background.is_empty());
    assert_eq!(terms_of(&ctx.glossary), ["Agent Knowledge", "Hub Note"]);

    // The cooldown restarts with the cleared session: the next signal searches right away.
    h.driver.tick();
    assert_eq!(h.run_io(), 1);
    assert_eq!(
        vault.searches()[1],
        strings(&["Grafana", "switched", "alerts"])
    );
    let ctx = h.closed_ctx(4, "ok.").expect("context");
    assert_eq!(
        ctx.background,
        strings(&["[Vault] Grafana / switched / alerts"])
    );
    assert_eq!(terms_of(&ctx.glossary), ["Agent Knowledge", "Hub Note"]);
}

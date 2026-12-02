//! Offline tests for the Obsidian AutoRAG adapter (`m2-obsidian-rag-plan` M2-T4).
//!
//! Every CLI call goes through a fake [`CliRunner`]; no real `bitefoundry-obsidian` or vault is used.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtt_core::{GlossaryEntry, NotesExport, VaultContextSource};
use rtt_notes::{
    resolve_context_vault, CliError, CliKind, CliOutput, CliRunner, ObsidianContextSource,
    RAG_CLI_TIMEOUT, VAULT_EXCERPT_MAX_CHARS,
};
use serde_json::{json, Value};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("rtt-rag-test-{label}-{}-{seq}", std::process::id()));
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

type Responder = Box<dyn Fn(&[String]) -> Result<CliOutput, CliError> + Send + Sync>;

struct FakeCliRunner {
    calls: Mutex<Vec<Vec<String>>>,
    responder: Responder,
}

impl FakeCliRunner {
    fn new(
        f: impl Fn(&[String]) -> Result<CliOutput, CliError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            responder: Box::new(f),
        })
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }

    fn version_calls(&self) -> usize {
        self.calls().iter().filter(|a| *a == &["--version"]).count()
    }

    /// Vault commands after `--json --vault <V>`.
    fn vault_commands(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|a| a.first().map(String::as_str) == Some("--json"))
            .map(|a| a[3..].to_vec())
            .collect()
    }
}

impl CliRunner for FakeCliRunner {
    fn run(
        &self,
        _program: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<CliOutput, CliError> {
        if args.first().map(String::as_str) == Some("--json") {
            assert_eq!(timeout, RAG_CLI_TIMEOUT);
        }
        self.calls.lock().unwrap().push(args.to_vec());
        (self.responder)(args)
    }
}

fn ok_out(stdout: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code: Some(0),
        stdout: stdout.to_string(),
        stderr: String::new(),
    })
}

fn ok_json(value: &Value) -> Result<CliOutput, CliError> {
    ok_out(&value.to_string())
}

fn err_json(message: &str) -> Result<CliOutput, CliError> {
    Ok(CliOutput {
        exit_code: Some(1),
        stdout: json!({"ok": false, "error": {"code": "not_found", "message": message}})
            .to_string(),
        stderr: String::new(),
    })
}

/// Places a fake `bitefoundry-obsidian` executable under `base` (contents never run).
fn fake_cli_dir(label: &str) -> TempDir {
    let dir = TempDir::new(label);
    let exe = CliKind::Obsidian.executable_names()[0];
    fs::write(dir.path().join(exe), b"fake binary").unwrap();
    dir
}

fn source(dir: &TempDir, vault: &str, runner: &Arc<FakeCliRunner>) -> ObsidianContextSource {
    ObsidianContextSource::with_runner(
        vault.to_string(),
        Some("RTT".to_string()),
        Arc::clone(runner) as Arc<dyn CliRunner>,
        Some(dir.path().as_os_str().to_owned()),
    )
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn listed(
    title: &str,
    rel_path: &str,
    aliases: &[&str],
    degree: (u64, u64),
    mtime_ms: i64,
) -> Value {
    json!({
        "vault_id": "v1",
        "rel_path": rel_path,
        "title": title,
        "folder": "",
        "aliases": aliases,
        "tags": [],
        "word_count": 10,
        "mtime_ms": mtime_ms,
        "backlink_count": degree.0,
        "outgoing_count": degree.1,
    })
}

fn hit(rel_path: &str, mtime_ms: i64) -> Value {
    json!({"rel_path": rel_path, "title": "t", "folder": "", "snippet": "s", "tags": [], "word_count": 1, "mtime_ms": mtime_ms})
}

fn detail(title: &str, body: &str, outgoing: Value, backlinks: Value) -> Value {
    json!({
        "summary": {"title": title, "rel_path": "ignored.md", "mtime_ms": 1},
        "raw_markdown": format!("---\ntags: [x]\n---\n# {title}\n{body}"),
        "parsed": {"body_plain": body, "word_count": 3},
        "backlinks": backlinks,
        "outgoing_links": outgoing,
        "images": [],
    })
}

fn version_ok(args: &[String]) -> Option<Result<CliOutput, CliError>> {
    (args == ["--version"]).then(|| ok_out("bitefoundry-obsidian 0.9.0\n"))
}

// ---------------------------------------------------------------------------
// resolve_context_vault
// ---------------------------------------------------------------------------

#[test]
fn resolve_context_vault_priority_off_and_blank() {
    let obsidian = NotesExport::Obsidian {
        vault: "export-vault".to_string(),
        vault_name: "Export".to_string(),
        folder: "RTT".to_string(),
    };
    let notion = NotesExport::Notion {
        parent: "p".to_string(),
        parent_title: "P".to_string(),
        review_db: None,
        review_db_title: None,
    };

    assert_eq!(
        resolve_context_vault(Some(" cli-vault "), "config-vault", &obsidian).as_deref(),
        Some("cli-vault")
    );
    assert_eq!(
        resolve_context_vault(None, " config-vault ", &obsidian).as_deref(),
        Some("config-vault")
    );
    assert_eq!(
        resolve_context_vault(None, "", &obsidian).as_deref(),
        Some("export-vault")
    );
    // Blank values fall through to the next source.
    assert_eq!(
        resolve_context_vault(Some("   "), "  ", &obsidian).as_deref(),
        Some("export-vault")
    );
    assert_eq!(
        resolve_context_vault(Some(""), "config-vault", &NotesExport::Off).as_deref(),
        Some("config-vault")
    );
    // "off" (any ASCII case) disables, even with an Obsidian export or a later config value.
    assert_eq!(
        resolve_context_vault(Some("off"), "config-vault", &obsidian),
        None
    );
    assert_eq!(resolve_context_vault(Some(" OFF "), "", &obsidian), None);
    assert_eq!(resolve_context_vault(None, "Off", &obsidian), None);
    // CLI override beats config "off".
    assert_eq!(
        resolve_context_vault(Some("cli-vault"), "off", &obsidian).as_deref(),
        Some("cli-vault")
    );
    // No vault anywhere: M1-only.
    assert_eq!(resolve_context_vault(None, "", &NotesExport::Off), None);
    assert_eq!(resolve_context_vault(None, "  ", &notion), None);
}

// ---------------------------------------------------------------------------
// Startup notice and one-time CLI discovery
// ---------------------------------------------------------------------------

#[test]
fn missing_cli_returns_one_notice_and_probes_path_once() {
    // A candidate exists but fails the --version check, so discovery reports "not found".
    let dir = fake_cli_dir("missing");
    let runner = FakeCliRunner::new(|args| {
        assert_eq!(
            args,
            ["--version"],
            "no vault command may run without the CLI"
        );
        ok_out("obsidian-desktop 1.0\n")
    });
    let src = source(&dir, "Work", &runner);

    let load = src.load_glossary();
    assert!(load.entries.is_empty());
    assert_eq!(
        load.notice.as_deref(),
        Some("Obsidian context unavailable: bitefoundry-obsidian not found.")
    );
    assert!(src.search_background(&strings(&["Stackbite"])).is_empty());
    assert_eq!(src.load_glossary().notice, load.notice);
    assert_eq!(runner.version_calls(), 1);
}

fn notice_for(
    vault: &str,
    respond: impl Fn() -> Result<CliOutput, CliError> + Send + Sync + 'static,
) -> Option<String> {
    let dir = fake_cli_dir("vault-fail");
    let runner = FakeCliRunner::new(move |args| version_ok(args).unwrap_or_else(&respond));
    let load = source(&dir, vault, &runner).load_glossary();
    assert!(load.entries.is_empty(), "{vault}");
    load.notice
}

#[test]
fn failed_vault_query_returns_actionable_notice() {
    assert_eq!(
        notice_for("Nope", || err_json("Vault 'Nope' not found")).as_deref(),
        Some("Could not load Obsidian context for 'Nope': Vault 'Nope' not found")
    );
    assert_eq!(
        notice_for("Slow", || Err(CliError::Timeout {
            timeout: RAG_CLI_TIMEOUT
        }))
        .as_deref(),
        Some("Could not load Obsidian context for 'Slow': timed out")
    );
    assert_eq!(
        notice_for("Garbled", || ok_out("not json")).as_deref(),
        Some("Could not load Obsidian context for 'Garbled': unexpected CLI output")
    );
}

// ---------------------------------------------------------------------------
// load_glossary
// ---------------------------------------------------------------------------

#[test]
fn load_glossary_filters_sorts_dedupes_and_returns_every_entry() {
    let dir = fake_cli_dir("glossary");
    let mut notes = vec![
        listed("Beta", "Beta.md", &[], (3, 0), 5),
        listed(
            "RTT 2026-12-03 0930",
            "RTT/RTT 2026-12-03 0930.md",
            &[],
            (50, 0),
            9,
        ),
        listed("stackbite", "Old/stackbite.md", &["old"], (1, 0), 999),
        listed("Recent", "Recent.md", &[], (2, 1), 9),
        listed("2026-12-03", "Daily/2026-12-03.md", &[], (50, 0), 9),
        listed("Some Brief", "RTT/Review/Some Brief.md", &[], (50, 0), 9),
        listed("   ", "Blank.md", &[], (50, 0), 9),
        listed("Hub", "Hub.md", &[], (12, 8), 1),
        listed("Adopt X", "RTT/Decisions/Adopt X.md", &[], (0, 0), 0),
        listed("RTT Roadmap", "RTT Roadmap.md", &[], (0, 0), 0),
        listed(
            " Stackbite ",
            "Projects/Stackbite.md",
            &["  stack bite ", "", "  "],
            (10, 5),
            1,
        ),
        listed("Alpha", "Alpha.md", &["A"], (1, 2), 5),
    ];
    for i in (0..30).rev() {
        notes.push(listed(
            &format!("Filler {i:02}"),
            &format!("F/{i}.md"),
            &[],
            (0, 0),
            0,
        ));
    }
    let list = json!({"notes": notes, "returned": notes.len(), "total": notes.len(), "has_more": false, "next_cursor": null});
    let runner = FakeCliRunner::new(move |args| version_ok(args).unwrap_or_else(|| ok_json(&list)));
    let src = source(&dir, "Work", &runner);

    let load = src.load_glossary();

    assert_eq!(load.notice, None);
    let mut expected: Vec<String> =
        strings(&["Hub", "Stackbite", "Recent", "Alpha", "Beta", "Adopt X"]);
    expected.extend((0..30).map(|i| format!("Filler {i:02}")));
    expected.push("RTT Roadmap".to_string());
    let terms: Vec<String> = load.entries.iter().map(|e| e.term.clone()).collect();
    assert_eq!(terms, expected);
    assert!(load.entries.len() > 25);
    assert_eq!(
        load.entries[1],
        GlossaryEntry {
            term: "Stackbite".to_string(),
            aliases: strings(&["stack bite"]),
            note: None,
        }
    );
    assert_eq!(load.entries[3].aliases, strings(&["A"]));
    assert_eq!(
        runner.calls(),
        vec![
            strings(&["--version"]),
            strings(&["--json", "--vault", "Work", "notes", "list", "--all"]),
        ]
    );
}

// ---------------------------------------------------------------------------
// search_background
// ---------------------------------------------------------------------------

#[test]
fn search_background_merges_terms_ranks_reads_top_two_and_one_outgoing_neighbor() {
    let dir = fake_cli_dir("search");
    let runner = FakeCliRunner::new(|args| {
        if let Some(v) = version_ok(args) {
            return v;
        }
        let cmd: Vec<&str> = args[3..].iter().map(String::as_str).collect();
        match cmd.as_slice() {
            ["search", "--limit", "3", "Stackbite"] => ok_json(&json!({"results": [
                hit("Projects/Stackbite.md", 100),
                hit("RTT/Review/Draft.md", 999),
                hit("RTT/Decisions/Adopt Stackbite.md", 50),
            ]})),
            ["search", "--limit", "3", "로드맵"] => ok_json(&json!({"results": [
                hit("RTT/Decisions/Adopt Stackbite.md", 50),
                hit("Notes/Old.md", 10),
            ]})),
            ["search", "--limit", "3", "Roadmap"] => ok_json(&json!({"results": [
                hit("Notes/Newer.md", 70),
                hit("RTT/Decisions/Adopt Stackbite.md", 50),
                hit("Projects/Stackbite.md", 100),
            ]})),
            ["notes", "read", "--full", "RTT/Decisions/Adopt Stackbite.md"] => ok_json(&detail(
                "Adopt Stackbite",
                "Decision: adopt Stackbite for the 로드맵.",
                json!([
                    {"target_raw": "Ghost", "target_resolved_path": null, "resolved": false},
                    {"target_raw": "Stackbite", "target_resolved_path": "Projects/Stackbite.md", "resolved": true},
                    {"target_raw": "Platform", "target_resolved_path": "Teams/Platform.md", "resolved": true},
                ]),
                json!([{"source_path": "Notes/Old.md", "source_title": "Old"}]),
            )),
            ["notes", "read", "--full", "Projects/Stackbite.md"] => ok_json(&detail(
                "Stackbite",
                "Stackbite is a multi-agent workspace.",
                json!([]),
                json!([]),
            )),
            ["notes", "read", "--full", "Teams/Platform.md"] => ok_json(&detail(
                "Platform",
                "Platform team owns   the\n\nrelease train.",
                json!([]),
                json!([]),
            )),
            other => panic!("unexpected command: {other:?}"),
        }
    });
    let src = source(&dir, "Work", &runner);

    let items = src.search_background(&strings(&[
        " Stackbite ",
        "",
        "로드맵",
        "Roadmap",
        "Ignored",
    ]));

    assert_eq!(
        items,
        strings(&[
            "[Adopt Stackbite] Decision: adopt Stackbite for the 로드맵.",
            "[Stackbite] Stackbite is a multi-agent workspace.",
            "[Platform] Platform team owns the release train.",
        ])
    );
    assert_eq!(
        runner.vault_commands(),
        vec![
            strings(&["search", "--limit", "3", "Stackbite"]),
            strings(&["search", "--limit", "3", "로드맵"]),
            strings(&["search", "--limit", "3", "Roadmap"]),
            strings(&[
                "notes",
                "read",
                "--full",
                "RTT/Decisions/Adopt Stackbite.md"
            ]),
            strings(&["notes", "read", "--full", "Projects/Stackbite.md"]),
            strings(&["notes", "read", "--full", "Teams/Platform.md"]),
        ]
    );
    assert!(runner
        .calls()
        .iter()
        .all(|a| a[0] == "--version" || a[1..3] == ["--vault", "Work"]));

    // Discovery stays cached across calls; blank-only terms run nothing.
    assert!(src.search_background(&strings(&["", "  "])).is_empty());
    assert_eq!(runner.version_calls(), 1);
}

#[test]
fn search_background_tolerates_failures_and_falls_back_to_backlinks() {
    let dir = fake_cli_dir("search-fail");
    let runner = FakeCliRunner::new(|args| {
        if let Some(v) = version_ok(args) {
            return v;
        }
        let cmd: Vec<&str> = args[3..].iter().map(String::as_str).collect();
        match cmd.as_slice() {
            ["search", "--limit", "3", "alpha"] => err_json("index busy"),
            ["search", "--limit", "3", "beta"] => {
                ok_json(&json!({"results": [hit("A.md", 20), hit("B.md", 10)]}))
            }
            ["notes", "read", "--full", "A.md"] => ok_json(&detail(
                "A",
                "beta notes",
                json!([{"target_raw": "Missing", "target_resolved_path": null, "resolved": false}]),
                json!([
                    {"source_path": "B.md"},
                    {"source_path": ""},
                    {"source_path": "RTT/Review/X.md"},
                    {"source_path": "C.md"},
                ]),
            )),
            ["notes", "read", "--full", "B.md"] => Err(CliError::Timeout {
                timeout: RAG_CLI_TIMEOUT,
            }),
            ["notes", "read", "--full", "C.md"] => ok_json(&json!({
                "summary": {"title": "C"},
                "raw_markdown": "Raw body from C",
                "backlinks": [],
                "outgoing_links": [],
            })),
            other => panic!("unexpected command: {other:?}"),
        }
    });
    let src = source(&dir, "Work", &runner);

    let items = src.search_background(&strings(&["alpha", "beta"]));

    assert_eq!(items, strings(&["[A] beta notes", "[C] Raw body from C"]));
    let reads: Vec<String> = runner
        .vault_commands()
        .into_iter()
        .filter(|c| c[0] == "notes")
        .map(|c| c[3].clone())
        .collect();
    assert_eq!(reads, strings(&["A.md", "B.md", "C.md"]));
}

#[test]
fn search_background_excerpts_multibyte_text_around_the_match() {
    let dir = fake_cli_dir("excerpt");
    let before: String = "가나다라마바사 ".repeat(40); // 320 chars
    let after: String = " 아자차카타파하".repeat(40);
    let long_korean = format!("{before}로드맵 확정 🚀{after}");
    let long_ascii = format!(
        "{} STACKBITE launch {}",
        "intro ".repeat(80),
        "tail ".repeat(80)
    );
    let short_body = "짧은 본문";
    let bodies = [
        ("K.md", "한국어", long_korean.clone()),
        ("E.md", "English", long_ascii.clone()),
        ("S.md", "Short", short_body.to_string()),
    ];
    let bodies_c = bodies.clone();
    let runner = FakeCliRunner::new(move |args| {
        if let Some(v) = version_ok(args) {
            return v;
        }
        let cmd: Vec<&str> = args[3..].iter().map(String::as_str).collect();
        match cmd.as_slice() {
            ["search", "--limit", "3", "로드맵"] => {
                ok_json(&json!({"results": [hit("K.md", 3)]}))
            }
            ["search", "--limit", "3", "stackbite"] => {
                ok_json(&json!({"results": [hit("E.md", 2)]}))
            }
            ["search", "--limit", "3", "짧은"] => ok_json(&json!({"results": [hit("S.md", 1)]})),
            ["notes", "read", "--full", path] => {
                let (_, title, body) = bodies_c.iter().find(|(p, ..)| p == path).unwrap();
                ok_json(&detail(title, body, json!([]), json!([])))
            }
            other => panic!("unexpected command: {other:?}"),
        }
    });
    let src = source(&dir, "Work", &runner);

    let korean = src.search_background(&strings(&["로드맵"]));
    let english = src.search_background(&strings(&["stackbite"]));
    let short = src.search_background(&strings(&["짧은"]));

    let excerpt_of = |item: &str, title: &str| {
        let prefix = format!("[{title}] ");
        assert!(item.starts_with(&prefix), "{item}");
        item[prefix.len()..].to_string()
    };
    let k = excerpt_of(&korean[0], "한국어");
    assert_eq!(k.chars().count(), VAULT_EXCERPT_MAX_CHARS);
    assert!(k.contains("로드맵 확정 🚀"), "{k}");
    assert!(long_korean.contains(&k));
    let e = excerpt_of(&english[0], "English");
    assert_eq!(e.chars().count(), VAULT_EXCERPT_MAX_CHARS);
    assert!(e.contains("STACKBITE launch"), "{e}");
    assert_eq!(short, strings(&["[Short] 짧은 본문"]));
}

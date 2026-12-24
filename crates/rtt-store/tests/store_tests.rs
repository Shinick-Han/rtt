use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{
    Config, EntryState, GlossaryEntry, Lang, NotesExport, Price, Provider, SentenceId, StopToken,
    Timestamp,
};
use rtt_store::{
    add_day_cost, add_day_cost_within, format_rfc3339_millis, load_config, load_day_cost_strict,
    load_day_cost_strict_within, load_dictate_prefs, load_glossary, load_recent_history,
    load_usage, load_usage_strict, parse_config_str, parse_glossary_str, parse_rfc3339_timestamp,
    prune_history, round_usd_6, save_day_cost, save_dictate_prefs, update_config_keys, DataStore,
    DictatePrefs, DictatePrefsLoadResult, StoreError, DEFAULT_USAGE_LOCK_TIMEOUT,
    GLOSSARY_FILE_NAME, HISTORY_ID_BASE,
};
use time::UtcOffset;

#[test]
fn stt_config_accepts_legacy_files_and_round_trips_all_backend_codes() {
    use rtt_core::SttBackend;
    let legacy = parse_config_str(r#"{"context_pairs":4}"#);
    assert!(legacy.notices.is_empty());
    assert_eq!(legacy.config.stt_backend, SttBackend::LiveCaptions);
    assert_eq!(legacy.config.stt_model, "");
    for backend in [
        SttBackend::LiveCaptions,
        SttBackend::OpenAi,
        SttBackend::Soniox,
    ] {
        let raw = serde_json::json!({
            "stt_backend": format!(" {} ", backend.as_str().to_ascii_uppercase()),
            "stt_model": "  custom-model  "
        });
        let loaded = parse_config_str(&raw.to_string());
        assert!(loaded.notices.is_empty());
        assert_eq!(loaded.config.stt_backend, backend);
        assert_eq!(loaded.config.stt_model, "custom-model");
        let encoded = serde_json::to_value(&loaded.config).unwrap();
        assert_eq!(encoded["stt_backend"], backend.as_str());
        assert_eq!(parse_config_str(&encoded.to_string()), loaded);
    }
}

#[test]
fn invalid_stt_settings_emit_field_notices() {
    for value in [serde_json::json!("other"), serde_json::json!(true)] {
        let loaded = parse_config_str(
            &serde_json::json!({"stt_backend": value, "stt_model": 12}).to_string(),
        );
        assert_eq!(
            loaded.config.stt_backend,
            rtt_core::SttBackend::LiveCaptions
        );
        assert!(loaded.config.stt_model.is_empty());
        assert_eq!(loaded.notices.len(), 2);
        for key in ["stt_backend", "stt_model"] {
            assert!(loaded.notices.iter().any(|notice| notice.contains(key)));
        }
    }
}

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-store-test-{prefix}-{}-{seq}",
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
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00 offset")
}

#[test]
fn config_missing_returns_default_without_creating_file() {
    let dir = TempDir::new("cfg-missing");
    let loaded = load_config(dir.path());
    assert_eq!(loaded.config, Config::default());
    assert!(loaded.notices.is_empty());
    assert!(!dir.path().join("config.json").exists());
}

#[test]
fn config_ignores_unknown_keys_and_falls_back_per_invalid_field() {
    let dir = TempDir::new("cfg-partial");
    let raw = r#"{
        "unknown_future_flag": true,
        "translate_model": "gpt-5.4-nano",
        "context_pairs": "not-a-number",
        "partial_translation": false,
        "max_hourly_usd": 1.25,
        "poll_interval_ms": -5,
        "prices": {
            "gpt-5.4-nano": {"input": 0.2, "cached_input": 0.02, "output": 1.0},
            "broken-model": {"input": "bad"}
        }
    }"#;
    fs::write(dir.path().join("config.json"), raw).expect("write config");

    let loaded = load_config(dir.path());
    assert_eq!(loaded.config.translate_model, "gpt-5.4-nano");
    assert_eq!(loaded.config.context_pairs, Config::default().context_pairs);
    assert!(!loaded.config.partial_translation);
    assert_eq!(loaded.config.max_hourly_usd, Some(1.25));
    assert_eq!(
        loaded.config.poll_interval_ms,
        Config::default().poll_interval_ms
    );
    assert_eq!(
        loaded.config.prices.get("gpt-5.4-nano"),
        Some(&Price {
            input: 0.2,
            cached_input: 0.02,
            output: 1.0,
        })
    );
    assert_eq!(loaded.config.prices.get("broken-model"), None);
    // 3 invalid items: context_pairs, poll_interval_ms, prices.broken-model
    assert_eq!(loaded.notices.len(), 3);
}

#[test]
fn k3_legacy_config_with_non_default_api_base_loads_as_custom_provider() {
    let dir = TempDir::new("cfg-legacy-api-base");
    fs::write(
        dir.path().join("config.json"),
        r#"{"api_base": "https://proxy.example.com/v1"}"#,
    )
    .expect("write legacy config");

    let loaded = load_config(dir.path());
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.config.provider, Provider::Custom);
    assert_eq!(
        loaded.config.effective_api_base(),
        "https://proxy.example.com/v1"
    );

    // Default OpenAI api_base without explicit provider remains Provider::OpenAi.
    let dir_default = TempDir::new("cfg-legacy-openai-base");
    fs::write(
        dir_default.path().join("config.json"),
        r#"{"api_base": "https://api.openai.com/v1"}"#,
    )
    .expect("write default base config");
    let loaded_default = load_config(dir_default.path());
    assert!(loaded_default.notices.is_empty());
    assert_eq!(loaded_default.config.provider, Provider::OpenAi);

    // Explicit provider takes precedence and invalid provider emits a notice.
    let dir_explicit = TempDir::new("cfg-explicit-provider");
    fs::write(
        dir_explicit.path().join("config.json"),
        r#"{"provider": "groq", "api_base": "https://proxy.example.com/v1"}"#,
    )
    .expect("write explicit provider");
    let loaded_explicit = load_config(dir_explicit.path());
    assert!(loaded_explicit.notices.is_empty());
    assert_eq!(loaded_explicit.config.provider, Provider::Groq);
    assert_eq!(
        loaded_explicit.config.effective_api_base(),
        "https://api.groq.com/openai/v1"
    );
}

#[test]
fn f_t1_update_config_keys_preserves_unknown_rejects_corrupt_creates_missing_and_merges_prices() {
    // 1. Creates missing file cleanly with F-2 keys and no API key value.
    let dir_new = TempDir::new("cfg-update-new");
    let cfg_path = dir_new.path().join("config.json");
    assert!(!cfg_path.exists());

    update_config_keys(
        dir_new.path(),
        &[
            ("provider", serde_json::json!("openrouter")),
            ("translate_model", serde_json::json!("openai/gpt-5.4-mini")),
            (
                "translate_extra",
                serde_json::json!({"reasoning_effort": "none"}),
            ),
            ("reply_model", serde_json::json!("openai/gpt-5.4-mini")),
            (
                "reply_extra",
                serde_json::json!({"reasoning_effort": "none"}),
            ),
            (
                "prices.openai/gpt-5.4-mini",
                serde_json::json!({"input": 0.75, "cached_input": 0.075, "output": 4.5}),
            ),
        ],
    )
    .expect("create new config.json");

    assert!(cfg_path.exists());
    let loaded = load_config(dir_new.path());
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.config.provider, Provider::OpenRouter);
    assert_eq!(loaded.config.translate_model, "openai/gpt-5.4-mini");
    assert_eq!(
        loaded.config.prices.get("openai/gpt-5.4-mini"),
        Some(&Price {
            input: 0.75,
            cached_input: 0.075,
            output: 4.5,
        })
    );
    let raw_new = fs::read_to_string(&cfg_path).expect("read created config");
    assert!(!raw_new.contains("sk-"));
    assert!(!raw_new.contains("api_key"));

    // 2. Preserves unknown keys and existing prices entries when merging.
    let dir_preserve = TempDir::new("cfg-update-preserve");
    fs::write(
        dir_preserve.path().join("config.json"),
        r#"{
            "custom_user_flag": "keep-me",
            "context_pairs": 7,
            "prices": {
                "existing-model": {"input": 1.0, "cached_input": 0.1, "output": 2.0}
            }
        }"#,
    )
    .expect("write initial config");

    update_config_keys(
        dir_preserve.path(),
        &[
            ("provider", serde_json::json!("groq")),
            ("translate_model", serde_json::json!("llama-3.1-8b-instant")),
            (
                "prices.new-model",
                serde_json::json!({"input": 0.5, "cached_input": 0.5, "output": 1.5}),
            ),
        ],
    )
    .expect("merge updates");

    let merged_val: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir_preserve.path().join("config.json")).expect("read merged"),
    )
    .expect("valid json");
    assert_eq!(merged_val["custom_user_flag"], "keep-me");
    assert_eq!(merged_val["context_pairs"], 7);
    assert_eq!(merged_val["provider"], "groq");
    assert_eq!(merged_val["translate_model"], "llama-3.1-8b-instant");
    assert_eq!(merged_val["prices"]["existing-model"]["input"], 1.0);
    assert_eq!(merged_val["prices"]["new-model"]["output"], 1.5);

    // Ensure no leftover temp files.
    let entries: Vec<_> = fs::read_dir(dir_preserve.path())
        .expect("read dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].file_name(), "config.json");

    // 3. Rejects corrupt JSON without overwriting.
    let dir_corrupt = TempDir::new("cfg-update-corrupt");
    let corrupt_text = "{ broken json";
    fs::write(dir_corrupt.path().join("config.json"), corrupt_text).expect("write corrupt");
    assert!(update_config_keys(
        dir_corrupt.path(),
        &[("provider", serde_json::json!("openai"))]
    )
    .is_err());
    assert_eq!(
        fs::read_to_string(dir_corrupt.path().join("config.json")).expect("read corrupt"),
        corrupt_text
    );

    // 4. Rejects non-object JSON root without overwriting.
    let dir_array = TempDir::new("cfg-update-array");
    fs::write(dir_array.path().join("config.json"), "[1, 2, 3]").expect("write array");
    assert!(update_config_keys(
        dir_array.path(),
        &[("provider", serde_json::json!("openai"))]
    )
    .is_err());
    assert_eq!(
        fs::read_to_string(dir_array.path().join("config.json")).expect("read array"),
        "[1, 2, 3]"
    );

    // 5. F-3: Invalid provider value in config.json falls back to OpenAi with notice.
    let dir_bad_prov = TempDir::new("cfg-bad-provider");
    fs::write(
        dir_bad_prov.path().join("config.json"),
        r#"{"provider": "unknown-vendor"}"#,
    )
    .expect("write invalid provider");
    let loaded_bad = load_config(dir_bad_prov.path());
    assert_eq!(loaded_bad.config.provider, Provider::OpenAi);
    assert_eq!(loaded_bad.notices.len(), 1);
}

#[test]
fn a4_4_broken_config_json_uses_defaults_and_emits_notice() {
    let dir = TempDir::new("cfg-broken");
    fs::write(dir.path().join("config.json"), "{ invalid json !!!").expect("write broken config");

    let loaded = load_config(dir.path());
    assert_eq!(loaded.config, Config::default());
    assert_eq!(loaded.notices.len(), 1);
}

#[test]
fn a4_4_broken_usage_json_falls_back_to_empty_with_notice() {
    let dir = TempDir::new("usage-broken");
    fs::write(dir.path().join("usage.json"), "not json").expect("write broken usage");

    let loaded = load_usage(dir.path());
    assert!(loaded.days.is_empty());
    assert_eq!(loaded.notices.len(), 1);
}

#[test]
fn usage_round_and_atomic_save_preserves_other_days() {
    let dir = TempDir::new("usage-save");

    save_day_cost(dir.path(), "2026-11-23", 0.0123456).expect("save day 1");
    save_day_cost(dir.path(), "2026-11-24", 0.0188834).expect("save day 2");

    let loaded = load_usage(dir.path());
    assert!(loaded.notices.is_empty());
    let mut expected = BTreeMap::new();
    expected.insert("2026-11-23".to_string(), round_usd_6(0.0123456));
    expected.insert("2026-11-24".to_string(), round_usd_6(0.0188834));
    assert_eq!(loaded.days, expected);

    // Ensure no temp file left behind.
    let entries: Vec<_> = fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].file_name(), "usage.json");
}

#[test]
fn a4_4_write_failures_return_error_without_panicking() {
    let dir = TempDir::new("write-fail");
    // Block data_dir creation by placing a regular file where a directory is expected.
    let blocked_dir = dir.path().join("blocked");
    fs::write(&blocked_dir, "i am a file").expect("write blocker file");

    let store = DataStore::with_offset(&blocked_dir, "sess-1", kst());
    assert!(store.save_day_cost("2026-11-24", 0.01).is_err());
    assert!(store
        .append_history(
            SentenceId(1),
            Timestamp::from_millis(1_795_520_712_345),
            "Hello.",
            "안녕.",
            "gpt-5.4-mini",
        )
        .is_err());

    // Also test read-only existing usage.json file.
    let ro_dir = dir.path().join("ro");
    fs::create_dir_all(&ro_dir).expect("create ro dir");
    let usage_path = ro_dir.join("usage.json");
    fs::write(&usage_path, "{}").expect("write usage");
    let mut perms = fs::metadata(&usage_path).expect("meta").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&usage_path, perms).expect("set readonly");

    // Ensure cleanup can remove it later.
    let res = save_day_cost(&ro_dir, "2026-11-24", 0.05);
    let mut clear_perms = fs::metadata(&usage_path).expect("meta").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    clear_perms.set_readonly(false);
    let _ = fs::set_permissions(&usage_path, clear_perms);

    // On Windows, renaming over a read-only file returns AccessDenied; accept either Err or Ok
    // if platform allows atomic replace, while the blocked_dir assertion above guarantees Err.
    let _ = res;
}

#[test]
fn history_rfc3339_roundtrip_and_dedup_revisions_in_place() {
    let dir = TempDir::new("history-dedup");
    let ts1 = parse_rfc3339_timestamp("2026-11-24T20:45:12.345+09:00").expect("parse ts1");
    let ts2 = parse_rfc3339_timestamp("2026-11-24T20:45:15.000+09:00").expect("parse ts2");
    assert_eq!(
        format_rfc3339_millis(ts1, kst()),
        "2026-11-24T20:45:12.345+09:00"
    );

    let store1 = DataStore::with_offset(dir.path(), "s1", kst());
    store1
        .append_history(
            SentenceId(1),
            ts1,
            "Well, that was.",
            "음, 그건.",
            "gpt-5.4-mini",
        )
        .expect("append 1");
    store1
        .append_history(SentenceId(2), ts2, "Second.", "둘째.", "gpt-5.4-mini")
        .expect("append 2");
    // Revision of id=1 in the same session should replace id=1 in place (staying before id=2).
    store1
        .append_history(
            SentenceId(1),
            ts1.add_ms(500),
            "Well, that was fast.",
            "와, 빠르네.",
            "gpt-5.4-mini",
        )
        .expect("append 1 rev");

    // Different session with same id=1 must NOT overwrite session s1's id=1.
    let store2 = DataStore::with_offset(dir.path(), "s2", kst());
    store2
        .append_history(
            SentenceId(1),
            ts2.add_ms(1000),
            "New session.",
            "새 세션.",
            "gpt-5.4-mini",
        )
        .expect("append s2 id 1");

    let loaded = load_recent_history(dir.path(), 10);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[0].source, "Well, that was fast.");
    assert_eq!(
        loaded.entries[0].translation.as_deref(),
        Some("와, 빠르네.")
    );
    assert_eq!(loaded.entries[1].source, "Second.");
    assert_eq!(loaded.entries[2].source, "New session.");
    assert_eq!(loaded.entries[0].id, SentenceId(HISTORY_ID_BASE));
    assert_eq!(loaded.entries[1].id, SentenceId(HISTORY_ID_BASE + 1));
    assert_eq!(loaded.entries[2].id, SentenceId(HISTORY_ID_BASE + 2));
    assert!(loaded.entries.iter().all(|e| e.state == EntryState::Done));
}

#[test]
fn history_loads_recent_limit_across_days_oldest_first_and_skips_corrupt_lines() {
    let dir = TempDir::new("history-multi");
    let store = DataStore::with_offset(dir.path(), "s1", kst());

    let day1 = parse_rfc3339_timestamp("2026-11-23T23:59:50.000+09:00").expect("day1");
    let day2 = parse_rfc3339_timestamp("2026-11-24T00:00:10.000+09:00").expect("day2");

    store
        .append_history(SentenceId(1), day1, "D1-1", "번역1", "gpt-5.4-mini")
        .expect("d1-1");
    store
        .append_history(
            SentenceId(2),
            day1.add_ms(1000),
            "D1-2",
            "번역2",
            "gpt-5.4-mini",
        )
        .expect("d1-2");
    store
        .append_history(SentenceId(1), day2, "D2-1", "번역3", "gpt-5.4-mini")
        .expect("d2-1");
    store
        .append_history(SentenceId(2), day2.add_ms(1000), "D2-2", "", "gpt-5.4-mini")
        .expect("d2-2");

    // Inject one corrupted line into day2 file.
    let day2_file = dir.path().join("history").join("2026-11-24.jsonl");
    let mut existing = fs::read_to_string(&day2_file).expect("read day2");
    existing.push_str("{corrupted line\n");
    fs::write(&day2_file, existing).expect("write corrupt line");

    let loaded = load_recent_history(dir.path(), 3);
    assert_eq!(loaded.notices.len(), 1);
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[0].source, "D1-2");
    assert_eq!(loaded.entries[1].source, "D2-1");
    assert_eq!(loaded.entries[2].source, "D2-2");
    assert_eq!(loaded.entries[2].translation, None);
}

#[test]
fn history_prunes_files_older_than_retention_days() {
    let dir = TempDir::new("history-prune");
    let history_dir = dir.path().join("history");
    fs::create_dir_all(&history_dir).expect("create history dir");

    fs::write(history_dir.join("2026-10-24.jsonl"), "").expect("old 31d");
    fs::write(history_dir.join("2026-10-25.jsonl"), "").expect("old 30d");
    fs::write(history_dir.join("2026-10-26.jsonl"), "").expect("keep 29d");
    fs::write(history_dir.join("2026-11-24.jsonl"), "").expect("today");
    fs::write(history_dir.join("notes.txt"), "keep non-jsonl").expect("other file");

    let now = parse_rfc3339_timestamp("2026-11-24T12:00:00.000+09:00").expect("now");
    let removed = prune_history(dir.path(), now, kst(), 30).expect("prune");
    assert_eq!(removed, 2);
    assert!(!history_dir.join("2026-10-24.jsonl").exists());
    assert!(!history_dir.join("2026-10-25.jsonl").exists());
    assert!(history_dir.join("2026-10-26.jsonl").exists());
    assert!(history_dir.join("2026-11-24.jsonl").exists());
    assert!(history_dir.join("notes.txt").exists());
}

#[test]
fn pt3_config_prices_merge_over_defaults_and_override_matching_id() {
    // 1. Having only gpt-4o in config.json keeps the built-in gpt-5.4-mini default.
    let dir_merge = TempDir::new("pt3-merge");
    fs::write(
        dir_merge.path().join("config.json"),
        r#"{
            "prices": {
                "gpt-4o": {"input": 2.5, "cached_input": 1.25, "output": 10.0}
            }
        }"#,
    )
    .expect("write merge config");

    let loaded = load_config(dir_merge.path());
    assert!(loaded.notices.is_empty());
    assert_eq!(
        loaded.config.prices.get("gpt-4o"),
        Some(&Price {
            input: 2.5,
            cached_input: 1.25,
            output: 10.0,
        })
    );
    assert_eq!(
        loaded.config.prices.get("gpt-5.4-mini"),
        Some(&Price {
            input: 0.75,
            cached_input: 0.075,
            output: 4.5,
        })
    );

    // 2. Same model ID in config.json overrides the built-in default; invalid entry is skipped with notice.
    let dir_override = TempDir::new("pt3-override");
    fs::write(
        dir_override.path().join("config.json"),
        r#"{
            "prices": {
                "gpt-5.4-mini": {"input": 1.25, "cached_input": 0.25, "output": 5.0},
                "broken-model": {"input": -1.0, "cached_input": 0.0, "output": 1.0}
            }
        }"#,
    )
    .expect("write override config");

    let loaded_override = load_config(dir_override.path());
    assert_eq!(
        loaded_override.config.prices.get("gpt-5.4-mini"),
        Some(&Price {
            input: 1.25,
            cached_input: 0.25,
            output: 5.0,
        })
    );
    assert_eq!(loaded_override.config.prices.get("broken-model"), None);
    assert_eq!(loaded_override.notices.len(), 1);
}

#[test]
fn nt1_load_config_notes_keys_valid_clamped_and_invalid_with_notices() {
    // 1. Valid notes keys including Obsidian export.
    let dir_valid = TempDir::new("nt1-notes-valid");
    fs::write(
        dir_valid.path().join("config.json"),
        r#"{
            "notes_enabled": false,
            "notes_model": "gpt-6-luna",
            "notes_extra": {"reasoning_effort": "low"},
            "notes_interval_s": 90,
            "notes_auto_summary": false,
            "notes_export": {
                "target": "obsidian",
                "vault": "v-1",
                "vault_name": "Work Vault",
                "folder": "Meetings"
            }
        }"#,
    )
    .expect("write valid notes config");

    let loaded = load_config(dir_valid.path());
    assert!(loaded.notices.is_empty(), "notices: {:?}", loaded.notices);
    assert!(!loaded.config.notes_enabled);
    assert_eq!(loaded.config.notes_model, "gpt-6-luna");
    assert_eq!(
        loaded.config.notes_extra.get("reasoning_effort"),
        Some(&serde_json::Value::String("low".to_string()))
    );
    assert_eq!(loaded.config.notes_interval_s, 90);
    assert!(!loaded.config.notes_auto_summary);
    assert_eq!(
        loaded.config.notes_export,
        NotesExport::Obsidian {
            vault: "v-1".to_string(),
            vault_name: "Work Vault".to_string(),
            folder: "Meetings".to_string(),
        }
    );

    // 2. Empty notes_model is allowed, notes_interval_s < 30 clamps to 30, Notion export parses.
    let dir_edge = TempDir::new("nt1-notes-edge");
    fs::write(
        dir_edge.path().join("config.json"),
        r#"{
            "notes_model": "",
            "notes_interval_s": 10,
            "notes_export": {
                "target": "notion",
                "parent": "p-9",
                "parent_title": "Team Notes"
            }
        }"#,
    )
    .expect("write edge notes config");

    let loaded_edge = load_config(dir_edge.path());
    assert!(
        loaded_edge.notices.is_empty(),
        "notices: {:?}",
        loaded_edge.notices
    );
    assert_eq!(loaded_edge.config.notes_model, "");
    assert_eq!(loaded_edge.config.notes_interval_s, 30);
    assert_eq!(
        loaded_edge.config.notes_export,
        NotesExport::Notion {
            parent: "p-9".to_string(),
            parent_title: "Team Notes".to_string(),
            review_db: None,
            review_db_title: None,
        }
    );

    // 3. Invalid values for all 6 keys fall back to defaults and emit 6 notices.
    let dir_bad = TempDir::new("nt1-notes-invalid");
    fs::write(
        dir_bad.path().join("config.json"),
        r#"{
            "notes_enabled": "yes",
            "notes_model": 123,
            "notes_extra": ["bad"],
            "notes_interval_s": -5,
            "notes_auto_summary": 1,
            "notes_export": {"target": "unknown"}
        }"#,
    )
    .expect("write invalid notes config");

    let loaded_bad = load_config(dir_bad.path());
    let defaults = Config::default();
    assert_eq!(loaded_bad.config.notes_enabled, defaults.notes_enabled);
    assert_eq!(loaded_bad.config.notes_model, defaults.notes_model);
    assert_eq!(loaded_bad.config.notes_extra, defaults.notes_extra);
    assert_eq!(
        loaded_bad.config.notes_interval_s,
        defaults.notes_interval_s
    );
    assert_eq!(
        loaded_bad.config.notes_auto_summary,
        defaults.notes_auto_summary
    );
    assert_eq!(loaded_bad.config.notes_export, NotesExport::Off);
    assert_eq!(
        loaded_bad.notices.len(),
        6,
        "notices: {:?}",
        loaded_bad.notices
    );

    // 4. Non-object notes_export falls back to Off with notice.
    let dir_bad_export = TempDir::new("nt1-notes-bad-export");
    fs::write(
        dir_bad_export.path().join("config.json"),
        r#"{"notes_export": "obsidian"}"#,
    )
    .expect("write non-object notes_export");
    let loaded_bad_export = load_config(dir_bad_export.path());
    assert_eq!(loaded_bad_export.config.notes_export, NotesExport::Off);
    assert_eq!(loaded_bad_export.notices.len(), 1);
}

#[test]
fn m0_review_config_keys_clamping_and_legacy_notion_compat() {
    // 1. Legacy Notion config without review_db/review_db_title + missing review keys uses defaults.
    let dir_legacy = TempDir::new("m0-review-legacy");
    fs::write(
        dir_legacy.path().join("config.json"),
        r#"{
            "notes_export": {
                "target": "notion",
                "parent": "p-1",
                "parent_title": "Hub"
            }
        }"#,
    )
    .expect("write legacy config");
    let loaded_legacy = load_config(dir_legacy.path());
    assert!(loaded_legacy.notices.is_empty());
    assert!(loaded_legacy.config.notes_review);
    assert_eq!(loaded_legacy.config.review_poll_s, 300);
    assert_eq!(
        loaded_legacy.config.notes_export,
        NotesExport::Notion {
            parent: "p-1".to_string(),
            parent_title: "Hub".to_string(),
            review_db: None,
            review_db_title: None,
        }
    );

    // 2. Explicit values + clamping lower bound (60) and upper bound (3600).
    let dir_low = TempDir::new("m0-review-low");
    fs::write(
        dir_low.path().join("config.json"),
        r#"{
            "notes_review": false,
            "review_poll_s": 10,
            "notes_export": {
                "target": "notion",
                "parent": "p-1",
                "parent_title": "Hub",
                "review_db": "db-7",
                "review_db_title": "Briefs"
            }
        }"#,
    )
    .expect("write low poll config");
    let loaded_low = load_config(dir_low.path());
    assert!(loaded_low.notices.is_empty());
    assert!(!loaded_low.config.notes_review);
    assert_eq!(loaded_low.config.review_poll_s, 60);
    assert_eq!(
        loaded_low.config.notes_export,
        NotesExport::Notion {
            parent: "p-1".to_string(),
            parent_title: "Hub".to_string(),
            review_db: Some("db-7".to_string()),
            review_db_title: Some("Briefs".to_string()),
        }
    );

    let dir_high = TempDir::new("m0-review-high");
    fs::write(
        dir_high.path().join("config.json"),
        r#"{"review_poll_s": 99999}"#,
    )
    .expect("write high poll config");
    let loaded_high = load_config(dir_high.path());
    assert!(loaded_high.notices.is_empty());
    assert_eq!(loaded_high.config.review_poll_s, 3_600);

    // 3. Invalid types fall back to defaults and emit notices.
    let dir_bad = TempDir::new("m0-review-bad");
    fs::write(
        dir_bad.path().join("config.json"),
        r#"{"notes_review": "on", "review_poll_s": -10}"#,
    )
    .expect("write invalid review config");
    let loaded_bad = load_config(dir_bad.path());
    assert!(loaded_bad.config.notes_review);
    assert_eq!(loaded_bad.config.review_poll_s, 300);
    assert_eq!(loaded_bad.notices.len(), 2);
}

#[test]
fn m1_t2_config_context_hint_trimmed_missing_default_and_wrong_type_notice() {
    let loaded = parse_config_str(r#"{"context_hint": "  RTT release planning  "}"#);
    assert_eq!(loaded.config.context_hint, "RTT release planning");
    assert!(loaded.notices.is_empty());

    let missing = parse_config_str(r#"{"context_pairs": 4}"#);
    assert_eq!(missing.config.context_hint, "");
    assert!(missing.notices.is_empty());

    let wrong = parse_config_str(r#"{"context_hint": 42, "context_pairs": 4}"#);
    assert_eq!(wrong.config.context_hint, "");
    assert_eq!(wrong.config.context_pairs, 4);
    assert_eq!(wrong.notices.len(), 1);
    assert!(wrong.notices[0].contains("'context_hint'"));
}

#[test]
fn m1_t2_config_context_hint_survives_settings_update() {
    let dir = TempDir::new("m1-context-hint-update");
    fs::write(
        dir.path().join("config.json"),
        r#"{"context_hint": "Quarterly review"}"#,
    )
    .expect("write config");
    update_config_keys(
        dir.path(),
        &[("translate_model", serde_json::json!("gpt-5.4-nano"))],
    )
    .expect("update config");
    let loaded = load_config(dir.path());
    assert_eq!(loaded.config.context_hint, "Quarterly review");
    assert_eq!(loaded.config.translate_model, "gpt-5.4-nano");
}

#[test]
fn m2_t2_config_with_utf8_bom_loads_instead_of_falling_back_to_defaults() {
    let dir = TempDir::new("m2-config-bom");
    fs::write(
        dir.path().join("config.json"),
        "\u{feff}{\"context_pairs\": 4, \"context_vault\": \"Work\"}\r\n",
    )
    .expect("write config");
    let loaded = load_config(dir.path());
    assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
    assert_eq!(loaded.config.context_pairs, 4);
    assert_eq!(loaded.config.context_vault, "Work");
}

#[test]
fn m3_update_config_keys_accepts_utf8_bom_and_speaker_diarization_parses() {
    let dir = TempDir::new("m3-config-update-bom");
    fs::write(
        dir.path().join("config.json"),
        "\u{feff}{\"context_vault\": \"Work\"}\r\n",
    )
    .expect("write config");
    update_config_keys(
        dir.path(),
        &[("speaker_diarization", serde_json::json!(false))],
    )
    .expect("update config with BOM");
    let loaded = load_config(dir.path());
    assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
    assert_eq!(loaded.config.context_vault, "Work");
    assert!(!loaded.config.speaker_diarization);

    let missing = parse_config_str("{}");
    assert!(missing.config.speaker_diarization);
    assert!(missing.notices.is_empty());

    let wrong = parse_config_str(r#"{"speaker_diarization": "yes", "context_pairs": 4}"#);
    assert!(wrong.config.speaker_diarization);
    assert_eq!(wrong.config.context_pairs, 4);
    assert_eq!(wrong.notices.len(), 1);
    assert!(wrong.notices[0].contains("'speaker_diarization'"));
}

#[test]
fn m5_soniox_native_translate_parses_and_defaults_to_true() {
    let off = parse_config_str(r#"{"soniox_native_translate": false}"#);
    assert!(!off.config.soniox_native_translate);
    assert!(off.notices.is_empty());

    let missing = parse_config_str("{}");
    assert!(missing.config.soniox_native_translate);
    assert!(missing.notices.is_empty());

    let wrong = parse_config_str(r#"{"soniox_native_translate": "no"}"#);
    assert!(wrong.config.soniox_native_translate);
    assert_eq!(wrong.notices.len(), 1);
    assert!(wrong.notices[0].contains("'soniox_native_translate'"));
}

#[test]
fn m2_t2_config_context_vault_trimmed_missing_default_and_wrong_type_notice() {
    let loaded = parse_config_str(r#"{"context_vault": "  Agent-Knowledge  "}"#);
    assert_eq!(loaded.config.context_vault, "Agent-Knowledge");
    assert!(loaded.notices.is_empty());

    let off = parse_config_str(r#"{"context_vault": " OFF "}"#);
    assert_eq!(off.config.context_vault, "OFF");

    let missing = parse_config_str(r#"{"context_pairs": 4}"#);
    assert_eq!(missing.config.context_vault, "");
    assert!(missing.notices.is_empty());

    let wrong = parse_config_str(r#"{"context_vault": true, "context_pairs": 4}"#);
    assert_eq!(wrong.config.context_vault, "");
    assert_eq!(wrong.config.context_pairs, 4);
    assert_eq!(wrong.notices.len(), 1);
    assert!(wrong.notices[0].contains("'context_vault'"));
}

#[test]
fn m2_t2_config_context_vault_survives_settings_update() {
    let dir = TempDir::new("m2-context-vault-update");
    fs::write(
        dir.path().join("config.json"),
        r#"{"context_vault": "Agent-Knowledge"}"#,
    )
    .expect("write config");
    update_config_keys(
        dir.path(),
        &[("translate_model", serde_json::json!("gpt-5.4-nano"))],
    )
    .expect("update config");
    let loaded = load_config(dir.path());
    assert_eq!(loaded.config.context_vault, "Agent-Knowledge");
    assert_eq!(loaded.config.translate_model, "gpt-5.4-nano");
}

fn term(term: &str) -> GlossaryEntry {
    GlossaryEntry {
        term: term.to_string(),
        aliases: Vec::new(),
        note: None,
    }
}

#[test]
fn m1_t2_glossary_missing_file_is_silent_and_not_created() {
    let dir = TempDir::new("m1-glossary-missing");
    let loaded = load_glossary(dir.path());
    assert!(loaded.entries.is_empty());
    assert!(loaded.notices.is_empty());
    assert!(!dir.path().join(GLOSSARY_FILE_NAME).exists());
}

#[test]
fn m1_t2_glossary_loads_string_and_object_forms_with_bom() {
    let dir = TempDir::new("m1-glossary-valid");
    let raw = "\u{feff}[\n  \"  RTT  \",\n  {\"term\": \" Stackbite \", \"aliases\": [\" stack byte \", \"\", \"stack bite\"], \"note\": \" multi-agent workspace \", \"extra\": 1},\n  {\"term\": \"Live Captions\", \"note\": \"  \"}\n]\n";
    fs::write(dir.path().join(GLOSSARY_FILE_NAME), raw).expect("write glossary");

    let loaded = load_glossary(dir.path());
    assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
    assert_eq!(
        loaded.entries,
        vec![
            term("RTT"),
            GlossaryEntry {
                term: "Stackbite".to_string(),
                aliases: vec!["stack byte".to_string(), "stack bite".to_string()],
                note: Some("multi-agent workspace".to_string()),
            },
            term("Live Captions"),
        ]
    );

    let empty = parse_glossary_str("[]");
    assert!(empty.entries.is_empty());
    assert!(empty.notices.is_empty());
}

#[test]
fn m1_t2_glossary_malformed_json_non_array_root_and_unreadable_file_emit_one_notice() {
    for raw in ["[\"RTT\",", "{\"term\": \"RTT\"}", "\"RTT\""] {
        let loaded = parse_glossary_str(raw);
        assert!(loaded.entries.is_empty(), "{raw}");
        assert_eq!(loaded.notices.len(), 1, "{raw}");
        assert!(loaded.notices[0].contains("glossary.json"), "{raw}");
    }

    let dir = TempDir::new("m1-glossary-unreadable");
    fs::create_dir(dir.path().join(GLOSSARY_FILE_NAME)).expect("create blocking dir");
    let loaded = load_glossary(dir.path());
    assert!(loaded.entries.is_empty());
    assert_eq!(loaded.notices.len(), 1);
    assert!(loaded.notices[0].starts_with("Could not read glossary.json"));
}

#[test]
fn m1_t2_glossary_skips_invalid_entries_and_fields_with_indexed_notices() {
    let raw = r#"[
        "RTT",
        42,
        {"aliases": ["x"]},
        {"term": "   "},
        "",
        {"term": "Stackbite", "aliases": "stack byte", "note": "workspace"},
        {"term": "Conduit", "aliases": ["con duit", 7], "note": 3},
        null
    ]"#;
    let loaded = parse_glossary_str(raw);
    assert_eq!(
        loaded.entries,
        vec![
            term("RTT"),
            GlossaryEntry {
                term: "Stackbite".to_string(),
                aliases: Vec::new(),
                note: Some("workspace".to_string()),
            },
            GlossaryEntry {
                term: "Conduit".to_string(),
                aliases: vec!["con duit".to_string()],
                note: None,
            },
        ]
    );
    assert_eq!(
        loaded.notices,
        vec![
            "Skipped glossary.json entry #2 (expected a term string or an object with a non-empty \"term\").".to_string(),
            "Skipped glossary.json entry #3 (expected a term string or an object with a non-empty \"term\").".to_string(),
            "Skipped glossary.json entry #4 (expected a term string or an object with a non-empty \"term\").".to_string(),
            "Skipped glossary.json entry #5 (expected a term string or an object with a non-empty \"term\").".to_string(),
            "Ignored invalid 'aliases' in glossary.json entry #6 (expected an array of strings).".to_string(),
            "Ignored non-string aliases in glossary.json entry #7.".to_string(),
            "Ignored invalid 'note' in glossary.json entry #7 (expected a string).".to_string(),
            "Skipped glossary.json entry #8 (expected a term string or an object with a non-empty \"term\").".to_string(),
        ]
    );
}

fn io_kind<T: std::fmt::Debug>(res: Result<T, StoreError>) -> ErrorKind {
    match res {
        Err(StoreError::Io { source, .. }) => source.kind(),
        other => panic!("expected an I/O error, got {other:?}"),
    }
}

fn hold_usage_lock(dir: &Path) -> File {
    let file = File::create(dir.join("usage.json.lock")).expect("create lock file");
    file.lock().expect("hold lock");
    file
}

#[test]
fn add_day_cost_accumulates_and_preserves_other_days() {
    let dir = TempDir::new("usage-add");
    let data_dir = dir.path().join("nested");
    assert_eq!(load_day_cost_strict(&data_dir, "2026-12-24").unwrap(), 0.0);

    assert_eq!(add_day_cost(&data_dir, "2026-12-23", 0.5).unwrap(), 0.5);
    let store = DataStore::with_offset(&data_dir, "s", kst());
    assert_eq!(store.add_day_cost("2026-12-24", 0.01).unwrap(), 0.01);
    assert_eq!(
        store
            .add_day_cost_within("2026-12-24", 0.0200004, Duration::ZERO, None)
            .unwrap(),
        0.03
    );

    assert_eq!(load_day_cost_strict(&data_dir, "2026-12-24").unwrap(), 0.03);
    assert_eq!(load_day_cost_strict(&data_dir, "2026-12-25").unwrap(), 0.0);
    let days = load_usage_strict(&data_dir).unwrap().days;
    assert_eq!(
        days.into_iter().collect::<Vec<_>>(),
        [
            ("2026-12-23".to_string(), 0.5),
            ("2026-12-24".to_string(), 0.03)
        ]
    );
    let mut names: Vec<_> = fs::read_dir(&data_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["usage.json", "usage.json.lock"]);
}

#[test]
fn strict_reads_and_non_positive_deltas_create_nothing() {
    let dir = TempDir::new("usage-no-write");
    let missing = dir.path().join("missing");
    for delta in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(add_day_cost(&missing, "2026-12-24", delta).unwrap(), 0.0);
    }
    assert_eq!(load_usage_strict(&missing).unwrap(), Default::default());
    assert!(!missing.exists());

    save_day_cost(dir.path(), "2026-12-24", 0.25).unwrap();
    assert_eq!(add_day_cost(dir.path(), "2026-12-24", 0.0).unwrap(), 0.25);
    assert_eq!(load_usage_strict(dir.path()).unwrap().days.len(), 1);
    assert!(!dir.path().join("usage.json.lock").exists());
}

#[test]
fn strict_usage_errors_leave_the_file_untouched() {
    const DAY: &str = "2026-12-24";
    let dir = TempDir::new("usage-strict-err");
    let path = dir.path().join("usage.json");

    for raw in ["", "{ broken", "[1, 2]"] {
        fs::write(&path, raw).unwrap();
        let errors = [
            load_usage_strict(dir.path()).unwrap_err(),
            load_day_cost_strict(dir.path(), DAY).unwrap_err(),
            add_day_cost(dir.path(), DAY, 0.0).unwrap_err(),
            add_day_cost(dir.path(), DAY, 0.1).unwrap_err(),
        ];
        for err in errors {
            match err {
                StoreError::Serialize(_) => assert_ne!(raw, "[1, 2]"),
                StoreError::Io { source, .. } => {
                    assert_eq!((raw, source.kind()), ("[1, 2]", ErrorKind::InvalidData));
                }
            }
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }

    for bad in ["\"0.5\"", "-0.5", "null"] {
        let raw = format!("{{\"{DAY}\": {bad}}}");
        fs::write(&path, &raw).unwrap();
        assert_eq!(
            io_kind(load_day_cost_strict(dir.path(), DAY)),
            ErrorKind::InvalidData
        );
        assert_eq!(
            io_kind(add_day_cost(dir.path(), DAY, 0.1)),
            ErrorKind::InvalidData
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        let loaded = load_usage_strict(dir.path()).unwrap();
        assert!(loaded.days.is_empty());
        assert_eq!(loaded.notices.len(), 1);
    }

    // A directory in place of the file is a read error, not a missing file.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(load_usage_strict(dir.path()).is_err());
    assert!(add_day_cost(dir.path(), DAY, 0.1).is_err());
}

#[test]
fn add_day_cost_keeps_other_invalid_entries_verbatim() {
    let dir = TempDir::new("usage-verbatim");
    let path = dir.path().join("usage.json");
    fs::write(
        &path,
        r#"{"2026-12-22": "typo", "2026-12-23": -1, "note": {"a": [null, 0.12345678]}, "2026-12-24": 0.1}"#,
    )
    .unwrap();

    assert_eq!(add_day_cost(dir.path(), "2026-12-24", 0.2).unwrap(), 0.3);

    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({
            "2026-12-22": "typo",
            "2026-12-23": -1,
            "note": {"a": [null, 0.12345678]},
            "2026-12-24": 0.3
        })
    );
    let loaded = load_usage_strict(dir.path()).unwrap();
    assert_eq!(loaded.days.len(), 1);
    assert_eq!(loaded.notices.len(), 1);
}

#[test]
fn usage_lock_wait_times_out_and_honors_the_stop_token() {
    const DAY: &str = "2026-12-24";
    let dir = TempDir::new("usage-lock");
    save_day_cost(dir.path(), DAY, 0.5).unwrap();
    let held = hold_usage_lock(dir.path());

    let started = Instant::now();
    assert_eq!(
        io_kind(add_day_cost_within(
            dir.path(),
            DAY,
            0.1,
            DEFAULT_USAGE_LOCK_TIMEOUT,
            None
        )),
        ErrorKind::TimedOut
    );
    assert!(started.elapsed() >= DEFAULT_USAGE_LOCK_TIMEOUT);
    assert_eq!(io_kind(load_usage_strict(dir.path())), ErrorKind::TimedOut);

    // A stop signalled mid-wait ends both kinds of wait long before the timeout.
    let long = Duration::from_secs(30);
    for write in [true, false] {
        let stop = StopToken::new();
        let stopper = stop.clone();
        let signal = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            stopper.stop();
        });
        let started = Instant::now();
        let res = if write {
            add_day_cost_within(dir.path(), DAY, 0.1, long, Some(&stop))
        } else {
            load_day_cost_strict_within(dir.path(), DAY, long, Some(&stop))
        };
        assert_eq!(io_kind(res), ErrorKind::Interrupted);
        assert!(started.elapsed() < Duration::from_secs(5));
        signal.join().unwrap();
    }

    drop(held);
    assert_eq!(add_day_cost(dir.path(), DAY, 0.1).unwrap(), 0.6);
}

#[test]
fn concurrent_add_day_cost_loses_nothing() {
    const THREADS: usize = 6;
    const ROUNDS: usize = 15;
    let dir = TempDir::new("usage-stress");
    thread::scope(|scope| {
        for t in 0..THREADS {
            let data_dir = dir.path();
            scope.spawn(move || {
                let own_day = format!("2026-11-{:02}", t + 1);
                // The wait covers every other thread's disk syncs, however slow the disk is.
                let wait = Duration::from_secs(60);
                for _ in 0..ROUNDS {
                    add_day_cost_within(data_dir, "2026-12-24", 0.000_001, wait, None).unwrap();
                    add_day_cost_within(data_dir, &own_day, 0.001, wait, None).unwrap();
                }
            });
        }
    });

    let loaded = load_usage_strict(dir.path()).unwrap();
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.days.len(), THREADS + 1);
    assert_eq!(loaded.days["2026-12-24"], 0.000_09);
    for t in 0..THREADS {
        assert_eq!(loaded.days[&format!("2026-11-{:02}", t + 1)], 0.015);
    }
}

#[test]
fn dictate_prefs_missing_file_loads_defaults_and_creates_nothing() {
    let dir = TempDir::new("dictate-missing");
    let missing = dir.path().join("missing");
    assert_eq!(
        load_dictate_prefs(&missing),
        DictatePrefsLoadResult::default()
    );
    assert!(!missing.exists());

    assert_eq!(
        load_dictate_prefs(dir.path()),
        DictatePrefsLoadResult::default()
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn dictate_prefs_round_trip_all_fields() {
    let dir = TempDir::new("dictate-round-trip");
    let data_dir = dir.path().join("nested");
    let off = DictatePrefs::default();
    let cases = [
        DictatePrefs {
            live: true,
            hold: true,
            remote: true,
            to: Some(Lang::ZhHans),
            submit: true,
        },
        // One field at a time, so swapped keys cannot pass.
        DictatePrefs {
            live: true,
            ..off.clone()
        },
        DictatePrefs {
            hold: true,
            ..off.clone()
        },
        DictatePrefs {
            remote: true,
            ..off.clone()
        },
        DictatePrefs {
            submit: true,
            ..off.clone()
        },
        off,
    ];
    for prefs in cases {
        save_dictate_prefs(&data_dir, &prefs).unwrap();
        let raw = fs::read_to_string(data_dir.join("dictate.json")).unwrap();
        assert!(raw.ends_with("}\n"));
        let saved: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({
                "live": prefs.live,
                "hold": prefs.hold,
                "remote": prefs.remote,
                "to": prefs.to.map(Lang::code),
                "submit": prefs.submit,
            })
        );
        assert_eq!(
            load_dictate_prefs(&data_dir),
            DictatePrefsLoadResult {
                prefs,
                ..Default::default()
            }
        );
    }
    // No temporary file is left behind.
    assert_eq!(fs::read_dir(&data_dir).unwrap().count(), 1);
}

#[test]
fn dictate_prefs_save_preserves_unknown_keys() {
    let dir = TempDir::new("dictate-unknown");
    let path = dir.path().join("dictate.json");
    fs::write(
        &path,
        "\u{feff}{\"live\": true, \"to\": \"ko\", \"future\": {\"a\": [null, 1]}}",
    )
    .unwrap();

    let mut loaded = load_dictate_prefs(dir.path());
    assert_eq!(loaded.notices, Vec::<String>::new());
    assert_eq!(loaded.prefs.to, Some(Lang::Ko));
    loaded.prefs.to = None;
    save_dictate_prefs(dir.path(), &loaded.prefs).unwrap();

    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({
            "live": true,
            "hold": false,
            "remote": false,
            "to": null,
            "submit": false,
            "future": {"a": [null, 1]}
        })
    );
}

#[test]
fn dictate_prefs_invalid_fields_fall_back_individually_with_notices() {
    let dir = TempDir::new("dictate-invalid-field");
    let path = dir.path().join("dictate.json");
    let valid = serde_json::json!({
        "live": true, "hold": true, "remote": true, "to": "zh-Hans", "submit": true
    });
    for (key, bad) in [
        ("live", serde_json::json!("yes")),
        ("hold", serde_json::json!(1)),
        ("remote", serde_json::json!(null)),
        ("to", serde_json::json!("xx")),
        ("to", serde_json::json!(false)),
        ("submit", serde_json::json!([])),
    ] {
        let mut root = valid.clone();
        root[key] = bad;
        fs::write(&path, root.to_string()).unwrap();

        let loaded = load_dictate_prefs(dir.path());
        assert_eq!(
            loaded.prefs,
            DictatePrefs {
                live: key != "live",
                hold: key != "hold",
                remote: key != "remote",
                to: (key != "to").then_some(Lang::ZhHans),
                submit: key != "submit",
            }
        );
        assert!(!loaded.corrupt, "{key}");
        assert_eq!(loaded.notices.len(), 1, "{key}");
        assert!(loaded.notices[0].contains(&format!("\"{key}\"")), "{key}");
    }
}

#[test]
fn dictate_prefs_corrupt_file_loads_defaults_and_refuses_overwrite() {
    let dir = TempDir::new("dictate-corrupt");
    let path = dir.path().join("dictate.json");
    let assert_refused = || {
        let loaded = load_dictate_prefs(dir.path());
        assert_eq!(loaded.prefs, DictatePrefs::default());
        assert!(loaded.corrupt);
        assert_eq!(loaded.notices.len(), 1);

        match save_dictate_prefs(dir.path(), &DictatePrefs::default()) {
            Err(StoreError::Io { path: at, source }) => {
                assert_eq!((at, source.kind()), (path.clone(), ErrorKind::InvalidData));
            }
            other => panic!("expected an I/O error, got {other:?}"),
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    };

    // The last case is not UTF-8, so it fails while reading.
    for raw in [&b""[..], b"{ broken", b"[1, 2]", b"null", b"\xff\xfe"] {
        fs::write(&path, raw).unwrap();
        assert_refused();
        assert_eq!(fs::read(&path).unwrap(), raw);
    }

    // A directory in place of the file is a read error, not a missing file.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_refused();
}

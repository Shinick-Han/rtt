//! Tests for `tui.json` `layout` persistence and validation (`say-plan` 3.5 & 6).

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rtt_session::{
    load_tui_config, parse_tui_config_str, save_tui_config, update_tui_layout_config, TuiConfig,
    TuiLayoutConfig, LAYOUT_PCT_MAX, LAYOUT_PCT_MIN,
};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_layout_cfg_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn layout_missing_defaults_to_empty_with_no_notices() {
    let res = parse_tui_config_str(r#"{"mouse": false, "notes_pane": true}"#);
    assert!(res.notices.is_empty());
    assert!(res.config.layout.is_empty());
    assert_eq!(res.config.layout, TuiLayoutConfig::default());
    assert!(!res.config.mouse);
}

#[test]
fn layout_valid_values_and_boundaries_parse_cleanly() {
    let res = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": 10,
                "notes_height": 35,
                "say_height": 90,
                "future_field": 50
            }
        }"#,
    );
    assert!(res.notices.is_empty(), "notices: {:?}", res.notices);
    assert_eq!(
        res.config.layout,
        TuiLayoutConfig {
            notes_width: Some(LAYOUT_PCT_MIN),
            notes_height: Some(35),
            say_height: Some(LAYOUT_PCT_MAX),
            summary_height: None,
            summary_width: None,
        }
    );
    assert!(!res.config.layout.is_empty());
}

#[test]
fn layout_invalid_and_out_of_range_values_emit_exact_notices_and_keep_valid_siblings() {
    let res = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": 45,
                "notes_height": "tall",
                "say_height": 120
            }
        }"#,
    );
    assert_eq!(res.config.layout.notes_width, Some(45));
    assert_eq!(res.config.layout.notes_height, None);
    assert_eq!(res.config.layout.say_height, None);
    assert_eq!(
        res.notices,
        vec![
            "Layout setting ignored: notes_height = \"tall\" (expected 10\u{2013}90)",
            "Layout setting ignored: say_height = 120 (expected 10\u{2013}90)",
        ]
    );

    // Additional invalid types: below min (9), negative (-5), float (40.5), bool, null.
    let edge = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": 9,
                "notes_height": 40.5,
                "say_height": true
            }
        }"#,
    );
    assert!(edge.config.layout.is_empty());
    assert_eq!(
        edge.notices,
        vec![
            "Layout setting ignored: notes_width = 9 (expected 10\u{2013}90)",
            "Layout setting ignored: notes_height = 40.5 (expected 10\u{2013}90)",
            "Layout setting ignored: say_height = true (expected 10\u{2013}90)",
        ]
    );

    let neg_and_null = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": -5,
                "notes_height": null,
                "say_height": 91
            }
        }"#,
    );
    assert!(neg_and_null.config.layout.is_empty());
    assert_eq!(
        neg_and_null.notices,
        vec![
            "Layout setting ignored: notes_width = -5 (expected 10\u{2013}90)",
            "Layout setting ignored: notes_height = null (expected 10\u{2013}90)",
            "Layout setting ignored: say_height = 91 (expected 10\u{2013}90)",
        ]
    );
}

#[test]
fn layout_non_object_emits_invalid_field_notice_without_affecting_other_keys() {
    let res = parse_tui_config_str(r#"{"mouse": false, "layout": 42}"#);
    assert!(!res.config.mouse);
    assert!(res.config.layout.is_empty());
    assert_eq!(
        res.notices,
        vec!["Invalid 'layout' value in tui.json; using default."]
    );
}

#[test]
fn update_tui_layout_config_preserves_unknown_keys_and_refuses_corrupt_file() {
    let dir = temp_dir("preserve_and_corrupt");
    let path = dir.join("tui.json");

    // Pre-populate tui.json with existing keys, unknown top-level key, and unknown layout sub-key.
    fs::write(
        &path,
        r#"{
  "mouse": false,
  "unknown_top": "keep-me",
  "layout": {
    "unknown_sub": 77,
    "notes_width": 40
  }
}
"#,
    )
    .expect("seed tui.json");

    // Update say_height and notes_width, leaving notes_height unset.
    let updated = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            notes_width: Some(55),
            notes_height: None,
            say_height: Some(30),
            summary_height: None,
            summary_width: None,
        },
    )
    .expect("update layout");
    assert!(updated);

    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read tui.json"))
            .expect("parse updated json");
    assert_eq!(raw["mouse"], false);
    assert_eq!(raw["unknown_top"], "keep-me");
    assert_eq!(raw["layout"]["unknown_sub"], 77);
    assert_eq!(raw["layout"]["notes_width"], 55);
    assert_eq!(raw["layout"]["say_height"], 30);
    assert!(raw["layout"].get("notes_height").is_none());

    let loaded = load_tui_config(&dir);
    assert!(loaded.notices.is_empty());
    assert!(!loaded.config.mouse);
    assert_eq!(
        loaded.config.layout,
        TuiLayoutConfig {
            notes_width: Some(55),
            notes_height: None,
            say_height: Some(30),
            summary_height: None,
            summary_width: None,
        }
    );

    // Resetting all known fields still keeps unknown_sub and unknown_top.
    let reset = update_tui_layout_config(&dir, &TuiLayoutConfig::default()).expect("reset layout");
    assert!(reset);
    let raw_after_reset: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read after reset"))
            .expect("parse json");
    assert_eq!(raw_after_reset["unknown_top"], "keep-me");
    assert_eq!(raw_after_reset["layout"]["unknown_sub"], 77);
    assert!(raw_after_reset["layout"].get("notes_width").is_none());
    assert!(raw_after_reset["layout"].get("say_height").is_none());

    // Corrupt file must never be overwritten.
    let corrupt = "{ not valid json";
    fs::write(&path, corrupt).expect("write corrupt");
    let refused = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            notes_width: Some(50),
            ..TuiLayoutConfig::default()
        },
    )
    .expect("corrupt should return Ok(false)");
    assert!(!refused);
    assert_eq!(fs::read_to_string(&path).expect("read corrupt"), corrupt);

    // Non-object root must never be overwritten.
    let array_root = "[1, 2, 3]";
    fs::write(&path, array_root).expect("write array");
    let refused_array = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            notes_width: Some(50),
            ..TuiLayoutConfig::default()
        },
    )
    .expect("array root should return Ok(false)");
    assert!(!refused_array);
    assert_eq!(fs::read_to_string(&path).expect("read array"), array_root);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn update_tui_layout_config_creates_file_and_omits_empty_layout_key() {
    let dir = temp_dir("create_and_omit");
    let path = dir.join("tui.json");

    let created = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            notes_width: Some(42),
            notes_height: None,
            say_height: None,
            summary_height: None,
            summary_width: None,
        },
    )
    .expect("create tui.json");
    assert!(created);
    assert_eq!(load_tui_config(&dir).config.layout.notes_width, Some(42));

    // Resetting the sole custom value omits the top-level "layout" key.
    let cleared = update_tui_layout_config(&dir, &TuiLayoutConfig::default()).expect("clear");
    assert!(cleared);
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert!(raw.get("layout").is_none());

    // save_tui_config omits "layout" when default, and round-trips when populated.
    let mut cfg = TuiConfig::default();
    save_tui_config(&dir, &cfg).expect("save default");
    let raw_default: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert!(raw_default.get("layout").is_none());

    cfg.layout.say_height = Some(28);
    save_tui_config(&dir, &cfg).expect("save custom");
    let reloaded = load_tui_config(&dir);
    assert!(reloaded.notices.is_empty());
    assert_eq!(reloaded.config.layout.say_height, Some(28));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn summary_layout_keys_parse_validate_persist_and_preserve_unknown_keys() {
    let valid = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": 40,
                "summary_height": 10,
                "summary_width": 90,
                "future_split_key": "keep"
            }
        }"#,
    );
    assert!(valid.notices.is_empty(), "notices: {:?}", valid.notices);
    assert_eq!(
        valid.config.layout,
        TuiLayoutConfig {
            notes_width: Some(40),
            notes_height: None,
            say_height: None,
            summary_height: Some(LAYOUT_PCT_MIN),
            summary_width: Some(LAYOUT_PCT_MAX),
        }
    );
    assert!(!valid.config.layout.is_empty());

    let invalid = parse_tui_config_str(
        r#"{
            "layout": {
                "notes_width": 45,
                "summary_height": 9,
                "summary_width": 91
            }
        }"#,
    );
    assert_eq!(invalid.config.layout.notes_width, Some(45));
    assert_eq!(invalid.config.layout.summary_height, None);
    assert_eq!(invalid.config.layout.summary_width, None);
    assert_eq!(
        invalid.notices,
        vec![
            "Layout setting ignored: summary_height = 9 (expected 10\u{2013}90)",
            "Layout setting ignored: summary_width = 91 (expected 10\u{2013}90)",
        ]
    );

    let wrong_types = parse_tui_config_str(
        r#"{
            "layout": {
                "summary_height": "half",
                "summary_width": 50.5
            }
        }"#,
    );
    assert!(wrong_types.config.layout.is_empty());
    assert_eq!(
        wrong_types.notices,
        vec![
            "Layout setting ignored: summary_height = \"half\" (expected 10\u{2013}90)",
            "Layout setting ignored: summary_width = 50.5 (expected 10\u{2013}90)",
        ]
    );

    let dir = temp_dir("summary_layout_roundtrip");
    let path = dir.join("tui.json");
    fs::write(
        &path,
        r#"{
  "mouse": true,
  "unknown_top": 123,
  "layout": {
    "unknown_sub": "stay",
    "say_height": 25
  }
}
"#,
    )
    .expect("seed tui.json");

    let updated = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            say_height: Some(25),
            summary_height: Some(62),
            summary_width: Some(44),
            ..TuiLayoutConfig::default()
        },
    )
    .expect("update summary layout");
    assert!(updated);

    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(raw["unknown_top"], 123);
    assert_eq!(raw["layout"]["unknown_sub"], "stay");
    assert_eq!(raw["layout"]["say_height"], 25);
    assert_eq!(raw["layout"]["summary_height"], 62);
    assert_eq!(raw["layout"]["summary_width"], 44);

    let loaded = load_tui_config(&dir);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.config.layout.summary_height, Some(62));
    assert_eq!(loaded.config.layout.summary_width, Some(44));

    // Resetting only summary_height removes it while keeping summary_width and unknown keys.
    let reset_one = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            say_height: Some(25),
            summary_height: None,
            summary_width: Some(44),
            ..TuiLayoutConfig::default()
        },
    )
    .expect("reset summary_height");
    assert!(reset_one);
    let raw_reset: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
    assert!(raw_reset["layout"].get("summary_height").is_none());
    assert_eq!(raw_reset["layout"]["summary_width"], 44);
    assert_eq!(raw_reset["layout"]["unknown_sub"], "stay");

    // Corrupt tui.json must not be overwritten.
    let corrupt = "{broken";
    fs::write(&path, corrupt).expect("write corrupt");
    let refused = update_tui_layout_config(
        &dir,
        &TuiLayoutConfig {
            summary_height: Some(55),
            ..TuiLayoutConfig::default()
        },
    )
    .expect("corrupt returns Ok(false)");
    assert!(!refused);
    assert_eq!(fs::read_to_string(&path).expect("read corrupt"), corrupt);

    let _ = fs::remove_dir_all(&dir);
}

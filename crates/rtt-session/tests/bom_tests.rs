//! Tests verifying UTF-8 BOM tolerance when reading and updating `<data_dir>/tui.json`
//! (`docs/tasks/W1-bom.md` B-1, B-2, B-3).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::Lang;
use rtt_session::{
    load_tui_config, parse_tui_config_str, update_tui_config_key, update_tui_layout_config,
    TuiConfig, TuiLayoutConfig,
};
use serde_json::Value;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-bom-{prefix}-{}-{seq}",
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

fn write_with_bom(dir: &Path, json: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(UTF8_BOM.len() + json.len());
    bytes.extend_from_slice(UTF8_BOM);
    bytes.extend_from_slice(json.as_bytes());
    fs::write(dir.join("tui.json"), &bytes).expect("write BOM tui.json");
    bytes
}

#[test]
fn b1_bom_tui_json_loads_keys_layout_and_target_language_without_notices() {
    let dir = TempDir::new("load");
    let body = r#"{
  "target_language": "ja",
  "mouse": false,
  "notes_pane": false,
  "keys": {
    "notes": "j",
    "summary": "F12"
  },
  "layout": {
    "notes_width": 45,
    "say_height": 30,
    "summary_height": 55
  },
  "unknown_custom": "keep"
}
"#;
    write_with_bom(dir.path(), body);

    let loaded = load_tui_config(dir.path());
    assert!(
        loaded.notices.is_empty(),
        "unexpected notices: {:?}",
        loaded.notices
    );
    assert_eq!(loaded.config.target_language, Lang::Ja);
    assert!(!loaded.config.mouse);
    assert!(!loaded.config.notes_pane);
    assert_eq!(
        loaded.config.keys.get("notes").map(String::as_str),
        Some("j")
    );
    assert_eq!(
        loaded.config.keys.get("summary").map(String::as_str),
        Some("F12")
    );
    assert_eq!(loaded.config.layout.notes_width, Some(45));
    assert_eq!(loaded.config.layout.say_height, Some(30));
    assert_eq!(loaded.config.layout.summary_height, Some(55));

    // Direct parse_tui_config_str also strips one leading UTF-8 BOM.
    let parsed = parse_tui_config_str(&format!("\u{feff}{body}"));
    assert!(parsed.notices.is_empty());
    assert_eq!(parsed.config, loaded.config);
}

#[test]
fn b2_update_single_key_and_layout_on_bom_file_preserves_other_keys_and_writes_without_bom() {
    // 1. update_tui_config_key on a BOM file.
    let dir1 = TempDir::new("update_key");
    write_with_bom(
        dir1.path(),
        r#"{
  "target_language": "ja",
  "keys": {
    "notes": "j"
  },
  "layout": {
    "notes_width": 42
  },
  "unknown_keep": 99
}
"#,
    );

    let updated = update_tui_config_key(dir1.path(), "target_language", Value::from("en"))
        .expect("update_tui_config_key");
    assert!(updated);

    let raw_bytes = fs::read(dir1.path().join("tui.json")).expect("read updated tui.json");
    assert!(
        !raw_bytes.starts_with(UTF8_BOM),
        "written tui.json must not start with UTF-8 BOM"
    );
    let parsed_json: Value = serde_json::from_slice(&raw_bytes).expect("valid UTF-8 JSON");
    assert_eq!(parsed_json["target_language"], Value::from("en"));
    assert_eq!(parsed_json["keys"]["notes"], Value::from("j"));
    assert_eq!(parsed_json["layout"]["notes_width"], Value::from(42));
    assert_eq!(parsed_json["unknown_keep"], Value::from(99));

    // 2. update_tui_layout_config on a BOM file.
    let dir2 = TempDir::new("update_layout");
    write_with_bom(
        dir2.path(),
        r#"{
  "target_language": "zh",
  "keys": {
    "memo": "u"
  },
  "layout": {
    "notes_width": 40,
    "unknown_layout_field": true
  },
  "unknown_top": "preserved"
}
"#,
    );

    let layout = TuiLayoutConfig {
        notes_width: Some(48),
        notes_height: None,
        say_height: Some(32),
        summary_height: None,
        summary_width: None,
    };
    let layout_updated =
        update_tui_layout_config(dir2.path(), &layout).expect("update_tui_layout_config");
    assert!(layout_updated);

    let raw_layout_bytes =
        fs::read(dir2.path().join("tui.json")).expect("read updated layout tui.json");
    assert!(
        !raw_layout_bytes.starts_with(UTF8_BOM),
        "layout update must write without UTF-8 BOM"
    );
    let layout_json: Value = serde_json::from_slice(&raw_layout_bytes).expect("valid UTF-8 JSON");
    assert_eq!(layout_json["target_language"], Value::from("zh"));
    assert_eq!(layout_json["keys"]["memo"], Value::from("u"));
    assert_eq!(layout_json["unknown_top"], Value::from("preserved"));
    assert_eq!(layout_json["layout"]["notes_width"], Value::from(48));
    assert_eq!(layout_json["layout"]["say_height"], Value::from(32));
    assert_eq!(
        layout_json["layout"]["unknown_layout_field"],
        Value::from(true)
    );
}

#[test]
fn b3_bom_followed_by_corrupt_non_object_or_second_bom_stays_corrupt_and_not_overwritten() {
    // 1. BOM + genuinely corrupt JSON.
    let dir_corrupt = TempDir::new("corrupt");
    let orig_corrupt = write_with_bom(dir_corrupt.path(), r#"{"keys": {"notes": "j""#);

    let loaded = load_tui_config(dir_corrupt.path());
    assert_eq!(loaded.config, TuiConfig::default());
    assert_eq!(
        loaded.notices,
        vec!["tui.json is corrupted; using defaults.".to_string()]
    );
    assert!(
        !update_tui_config_key(dir_corrupt.path(), "notes_pane", Value::from(false))
            .expect("update_tui_config_key")
    );
    assert!(
        !update_tui_layout_config(dir_corrupt.path(), &TuiLayoutConfig::default())
            .expect("update_tui_layout_config")
    );
    assert_eq!(
        fs::read(dir_corrupt.path().join("tui.json")).expect("read"),
        orig_corrupt,
        "corrupt BOM tui.json must not be overwritten"
    );

    // 2. BOM + valid JSON that is not an object.
    let dir_array = TempDir::new("array");
    let orig_array = write_with_bom(dir_array.path(), "[1, 2, 3]");

    let loaded_arr = load_tui_config(dir_array.path());
    assert_eq!(loaded_arr.config, TuiConfig::default());
    assert_eq!(
        loaded_arr.notices,
        vec!["tui.json has an invalid format; using defaults.".to_string()]
    );
    assert!(
        !update_tui_config_key(dir_array.path(), "notes_pane", Value::from(false))
            .expect("update_tui_config_key")
    );
    assert!(
        !update_tui_layout_config(dir_array.path(), &TuiLayoutConfig::default())
            .expect("update_tui_layout_config")
    );
    assert_eq!(
        fs::read(dir_array.path().join("tui.json")).expect("read"),
        orig_array
    );

    // 3. Double BOM: only a single leading BOM is skipped, so a second BOM fails parsing.
    let dir_double = TempDir::new("double_bom");
    let mut double_bytes = Vec::new();
    double_bytes.extend_from_slice(UTF8_BOM);
    double_bytes.extend_from_slice(UTF8_BOM);
    double_bytes.extend_from_slice(br#"{"target_language": "ja"}"#);
    fs::write(dir_double.path().join("tui.json"), &double_bytes).expect("write double BOM");

    let loaded_double = load_tui_config(dir_double.path());
    assert_eq!(loaded_double.config, TuiConfig::default());
    assert_eq!(
        loaded_double.notices,
        vec!["tui.json is corrupted; using defaults.".to_string()]
    );
    assert!(
        !update_tui_config_key(dir_double.path(), "notes_pane", Value::from(false))
            .expect("update_tui_config_key")
    );
    assert_eq!(
        fs::read(dir_double.path().join("tui.json")).expect("read"),
        double_bytes
    );
}

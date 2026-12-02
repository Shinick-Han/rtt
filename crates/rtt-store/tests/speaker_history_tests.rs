use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::{Lang, SentenceId, Speaker};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, render_live_markdown, DataStore};
use time::UtcOffset;

static SPEAKER_HIST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = SPEAKER_HIST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-store-speaker-{tag}-{}-{seq}",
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

#[test]
fn sp8_history_roundtrips_speaker_and_omits_key_when_none() {
    let dir = TempDir::new("sp8-roundtrip");
    let base = parse_rfc3339_timestamp("2026-11-26T00:30:00.000+09:00").expect("ts");
    let store = DataStore::with_offset(dir.path(), "sess-sp8", kst());

    store
        .append_history_with_speaker(SentenceId(1), base, "No speaker line.", "번역.", "m", None)
        .expect("append none");
    store
        .append_history_with_speaker(
            SentenceId(2),
            base.add_ms(1_000),
            "Them line.",
            "상대 번역.",
            "m",
            Some(Speaker::Them),
        )
        .expect("append them");
    store
        .append_history_with_speaker(
            SentenceId(3),
            base.add_ms(2_000),
            "Me line.",
            "",
            "",
            Some(Speaker::Me),
        )
        .expect("append me");
    store
        .append_history_with_speaker(
            SentenceId(4),
            base.add_ms(3_000),
            "Unknown line.",
            "미확인 번역.",
            "m",
            Some(Speaker::Unknown),
        )
        .expect("append unknown");

    let raw = fs::read_to_string(dir.path().join("history").join("2026-11-26.jsonl"))
        .expect("read jsonl");
    let lines: Vec<&str> = raw.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(
        !lines[0].contains("\"speaker\""),
        "None speaker must omit speaker key: {}",
        lines[0]
    );
    assert!(lines[1].contains("\"speaker\":\"them\""));
    assert!(lines[2].contains("\"speaker\":\"me\""));
    assert!(lines[3].contains("\"speaker\":\"unknown\""));

    let loaded = load_recent_history(dir.path(), 10);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.entries.len(), 4);
    assert_eq!(loaded.entries[0].speaker, None);
    assert_eq!(loaded.entries[1].speaker, Some(Speaker::Them));
    assert_eq!(loaded.entries[2].speaker, Some(Speaker::Me));
    assert_eq!(loaded.entries[2].translation, None);
    assert_eq!(loaded.entries[3].speaker, Some(Speaker::Unknown));
}

#[test]
fn e_t7_store_roundtrips_lang_and_reads_legacy_lines_without_lang() {
    let dir = TempDir::new("e-t7-lang");
    let base = parse_rfc3339_timestamp("2026-11-26T11:00:00.000+09:00").expect("ts");
    let hist_dir = dir.path().join("history");
    fs::create_dir_all(&hist_dir).expect("mkdir");
    fs::write(
        hist_dir.join("2026-11-26.jsonl"),
        "{\"id\":1,\"session\":\"old\",\"at\":\"2026-11-26T10:59:00.000+09:00\",\"source\":\"Old.\",\"translation\":\"옛날.\",\"model\":\"m\"}\n",
    )
    .expect("write legacy");

    let store = DataStore::with_offset(dir.path(), "sess-lang", kst());
    store
        .append_history_with_meta(
            SentenceId(1),
            base,
            "No lang.",
            "언어 없음.",
            "m",
            None,
            None,
        )
        .expect("append none");
    store
        .append_history_with_meta(
            SentenceId(2),
            base.add_ms(1_000),
            "Simplified Chinese.",
            "중국어.",
            "m",
            Some(Speaker::Them),
            Some(Lang::ZhHans),
        )
        .expect("append zh-Hans");

    let raw = fs::read_to_string(hist_dir.join("2026-11-26.jsonl")).expect("read jsonl");
    let lines: Vec<&str> = raw.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(!lines[1].contains("\"lang\""), "None lang must be omitted");
    assert!(lines[2].contains("\"lang\":\"zh-Hans\""));

    let loaded = load_recent_history(dir.path(), 10);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[0].lang, None);
    assert_eq!(loaded.entries[1].lang, None);
    assert_eq!(loaded.entries[2].lang, Some(Lang::ZhHans));
    assert_eq!(loaded.entries[2].speaker, Some(Speaker::Them));
}

#[test]
fn m3_history_roundtrips_speaker_label_and_markdown_renders_it() {
    let dir = TempDir::new("m3-label");
    let base = parse_rfc3339_timestamp("2026-12-03T10:00:00.000+09:00").expect("ts");
    let store = DataStore::with_offset(dir.path(), "sess-m3", kst());

    store
        .append_history_with_speaker_label(
            SentenceId(1),
            base,
            "Can we ship?",
            "t1",
            "m",
            Some(Speaker::Them),
            None,
            Some("Alice".to_string()),
        )
        .expect("append alice");
    store
        .append_history_with_meta(
            SentenceId(2),
            base.add_ms(1_000),
            "Plain.",
            "t2",
            "m",
            Some(Speaker::Them),
            None,
        )
        .expect("append plain");
    store
        .append_history_with_speaker_label(
            SentenceId(3),
            base.add_ms(2_000),
            "Yes.",
            "",
            "",
            Some(Speaker::Me),
            None,
            Some("Speaker 1".to_string()),
        )
        .expect("append me");

    let raw = fs::read_to_string(dir.path().join("history").join("2026-12-03.jsonl"))
        .expect("read jsonl");
    let lines: Vec<&str> = raw.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[0].contains(r#""speaker_label":"Alice""#),
        "{}",
        lines[0]
    );
    assert!(!lines[1].contains("speaker_label"), "{}", lines[1]);

    let loaded = load_recent_history(dir.path(), 10);
    assert!(loaded.notices.is_empty());
    let labels: Vec<Option<&str>> = loaded
        .entries
        .iter()
        .map(|e| e.speaker_label.as_deref())
        .collect();
    assert_eq!(labels, vec![Some("Alice"), None, Some("Speaker 1")]);

    let md = render_live_markdown(&loaded.entries, kst());
    assert!(md.contains("** (Alice) Can we ship?\n"), "{md}");
    assert!(md.contains("** Plain.\n"), "{md}");
    assert!(md.contains("** (Me) Yes.\n"), "{md}");
}

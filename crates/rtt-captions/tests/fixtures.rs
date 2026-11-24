//! Fixture regression tests (A1.1) and S1–S7 invariant verification (A1.2).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rtt_captions::{load_snapshots_file, Segmenter, MAX_SENTENCE_CHARS};
use rtt_core::{CaptionEvent, CaptionSource, Phase, SourceStatus, StopToken, Timestamp};
use rtt_testkit::{load_jsonl_file, ReplayMode, ReplayRecord, ReplaySource};

const FIXTURE_BASE_TS_MS: i64 = 1_700_000_000_000;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("captions")
}

/// Checks invariants S1–S7 on a full `CaptionEvent` stream.
fn verify_invariants(events: &[CaptionEvent], baseline_texts: &[&str]) -> Result<(), String> {
    let mut ready_seen = false;
    let mut max_id = 0u64;
    let mut last_for_id: HashMap<u64, (String, Phase)> = HashMap::new();

    for (idx, event) in events.iter().enumerate() {
        match event {
            CaptionEvent::Status(SourceStatus::Ready) => {
                ready_seen = true;
            }
            CaptionEvent::Status(_) => {}
            CaptionEvent::Sentence(u) => {
                // S6: no Sentence before Ready.
                if !ready_seen {
                    return Err(format!(
                        "S6 violation at event {idx}: Sentence before Ready"
                    ));
                }
                if u.id.0 == 0 {
                    return Err(format!("S1 violation at event {idx}: id is 0"));
                }

                // S5: trimmed, no consecutive/control whitespace, non-empty, <= 400 chars.
                if u.text.is_empty() {
                    return Err(format!("S5 violation at event {idx}: empty text"));
                }
                if u.text != u.text.trim() {
                    return Err(format!(
                        "S5 violation at event {idx}: untrimmed text {:?}",
                        u.text
                    ));
                }
                if u.text.contains("  ")
                    || u.text.contains('\n')
                    || u.text.contains('\r')
                    || u.text.contains('\t')
                {
                    return Err(format!(
                        "S5 violation at event {idx}: unnormalized whitespace {:?}",
                        u.text
                    ));
                }
                let char_len = u.text.chars().count();
                if char_len > MAX_SENTENCE_CHARS {
                    return Err(format!(
                        "S5 violation at event {idx}: char_len={char_len} > {MAX_SENTENCE_CHARS}"
                    ));
                }

                // S7: startup baseline text must never be emitted.
                for &base in baseline_texts {
                    if !base.is_empty() && u.text == base {
                        return Err(format!(
                            "S7 violation at event {idx}: emitted startup baseline text {base:?}"
                        ));
                    }
                }

                if let Some((prev_text, prev_phase)) = last_for_id.get(&u.id.0) {
                    // S2: no duplicate (text, phase) for same id.
                    if prev_text == &u.text && *prev_phase == u.phase {
                        return Err(format!(
                            "S2 violation at event {idx}: duplicate (text, phase) for id {}",
                            u.id
                        ));
                    }
                    // S3 & S4: updates/revisions only allowed for the two most recent ids.
                    if u.id.0 < max_id.saturating_sub(1) {
                        return Err(format!(
                            "S3 violation at event {idx}: updated id {} when max_id={max_id}",
                            u.id
                        ));
                    }
                } else {
                    // S1: new id increments strictly by 1.
                    if u.id.0 != max_id + 1 {
                        return Err(format!(
                            "S1 violation at event {idx}: expected new id {}, got {}",
                            max_id + 1,
                            u.id
                        ));
                    }
                    max_id = u.id.0;
                }

                last_for_id.insert(u.id.0, (u.text.clone(), u.phase));
            }
        }
    }

    Ok(())
}

/// Runs `Segmenter` on a snapshot fixture file and produces [`ReplayRecord`] events matching
/// `rtt-testkit`'s canonical JSONL format.
fn run_fixture(snapshot_path: &PathBuf) -> Vec<ReplayRecord> {
    let snapshots = load_snapshots_file(snapshot_path).expect("load snapshots fixture");
    let mut records = Vec::new();
    records.push(ReplayRecord {
        t_ms: 0,
        event: CaptionEvent::Status(SourceStatus::Starting),
    });

    let initial_text = snapshots
        .first()
        .filter(|s| s.t_ms == 0)
        .map_or("", |s| s.text.as_str());
    let mut segmenter = Segmenter::with_initial_snapshot(initial_text);

    records.push(ReplayRecord {
        t_ms: 0,
        event: CaptionEvent::Status(SourceStatus::Ready),
    });

    let base = Timestamp::from_millis(FIXTURE_BASE_TS_MS);
    for snap in snapshots {
        let at = base.add_ms(i64::try_from(snap.t_ms).expect("t_ms fits i64"));
        for update in segmenter.push_snapshot(&snap.text, at) {
            records.push(ReplayRecord {
                t_ms: snap.t_ms,
                event: CaptionEvent::Sentence(update),
            });
        }
    }
    records
}

#[test]
fn all_synthetic_fixtures_match_expected_and_invariants_a1_1() {
    let cases = [
        ("synthetic_01_growth_and_revisions", vec![]),
        (
            "synthetic_02_abbreviations_and_rolling",
            vec!["Pre-existing line one.", "Pre-existing line two."],
        ),
        (
            "synthetic_03_long_400chars_and_edge_cases",
            vec!["Ready to caption in English (United States)"],
        ),
    ];

    let dir = fixtures_dir();
    for (name, baseline_texts) in cases {
        let snap_path = dir.join(format!("{name}.snapshots.jsonl"));
        let expected_path = dir.join(format!("{name}.expected.jsonl"));

        let actual = run_fixture(&snap_path);
        let expected = load_jsonl_file(&expected_path)
            .unwrap_or_else(|e| panic!("failed to load {expected_path:?}: {e}"));

        assert_eq!(actual, expected, "fixture mismatch for {name}");

        let events: Vec<CaptionEvent> = actual.iter().map(|r| r.event.clone()).collect();
        verify_invariants(&events, &baseline_texts)
            .unwrap_or_else(|e| panic!("invariant failure on {name}: {e}"));

        // Verify expected file replays cleanly through `rtt-testkit::ReplaySource`.
        let replay = Box::new(
            ReplaySource::from_jsonl_file(&expected_path, ReplayMode::Immediate)
                .expect("load expected into ReplaySource"),
        );
        let replayed = Arc::new(Mutex::new(Vec::new()));
        let sink_buf = Arc::clone(&replayed);
        replay.run(
            Box::new(move |ev| sink_buf.lock().expect("lock").push(ev)),
            StopToken::new(),
        );
        assert_eq!(*replayed.lock().expect("lock"), events);
    }
}

#[test]
fn randomized_adversarial_snapshots_never_violate_s1_to_s7_a1_2() {
    // Deterministic LCG for reproducible property-style fuzzing with zero extra dependencies.
    let mut seed: u64 = 0x5EED_CAFE_BABE_1234;
    let mut next_u64 = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed
    };

    let vocab = [
        "hello",
        "world",
        "U.S.",
        "e.g.",
        "Dr.",
        "3.14",
        "caption",
        "testing",
        "streaming",
        "sentence",
        "revision",
        "update",
        "window",
        "scroll",
        "superlongunbrokenwordwithoutanyspaces",
        "日本語",
    ];
    let puncts = ["", "", "", ".", "?", "!", ",", "\n", "  "];

    for trial in 0..50u64 {
        let init = if trial % 3 == 0 {
            "Initial baseline sentence."
        } else if trial % 3 == 1 {
            "Ready to caption in English (United States)"
        } else {
            ""
        };

        let mut seg = Segmenter::with_initial_snapshot(init);
        let mut events = vec![
            CaptionEvent::Status(SourceStatus::Starting),
            CaptionEvent::Status(SourceStatus::Ready),
        ];

        let mut buffer = String::from(init);
        let mut t = 0i64;

        for step in 0..40u64 {
            t += 50;
            let action = next_u64() % 10;
            match action {
                0 => {
                    // Empty / whitespace gap.
                    for u in seg.push_snapshot("", Timestamp::from_millis(t)) {
                        events.push(CaptionEvent::Sentence(u));
                    }
                    continue;
                }
                1 => {
                    // Simulate rolling window dropping prefix.
                    if buffer.len() > 25 {
                        let cut = (next_u64() as usize) % (buffer.len() / 2).max(1);
                        let safe_cut = buffer.ceil_char_boundary(cut);
                        buffer = buffer[safe_cut..].to_string();
                    }
                }
                2 => {
                    // Simulate pause period being removed.
                    if buffer.ends_with('.') {
                        buffer.pop();
                    }
                }
                3 => {
                    // Simulate sudden >400-char burst.
                    let repeated = "burstword ".repeat(55);
                    buffer.push_str(&repeated);
                }
                4 if step % 10 == 0 => {
                    // Simulate Lost -> Ready reconnect mid-session.
                    events.push(CaptionEvent::Status(SourceStatus::Lost {
                        reason: "synthetic drop".to_string(),
                    }));
                    seg.reset_for_reconnect("");
                    events.push(CaptionEvent::Status(SourceStatus::Ready));
                    buffer.clear();
                }
                _ => {
                    // Append random words + punctuation.
                    let count = 1 + (next_u64() % 6) as usize;
                    for _ in 0..count {
                        let w = vocab[(next_u64() as usize) % vocab.len()];
                        let p = puncts[(next_u64() as usize) % puncts.len()];
                        if !buffer.is_empty() && !buffer.ends_with('\n') {
                            buffer.push(' ');
                        }
                        buffer.push_str(w);
                        buffer.push_str(p);
                    }
                }
            }

            // Cap buffer size roughly like Live Captions' rolling display.
            if buffer.len() > 1_200 {
                let start = buffer.ceil_char_boundary(buffer.len() - 700);
                buffer = buffer[start..].to_string();
            }

            for u in seg.push_snapshot(&buffer, Timestamp::from_millis(t)) {
                events.push(CaptionEvent::Sentence(u));
            }
        }

        let baselines: Vec<&str> = if init.is_empty() { vec![] } else { vec![init] };
        verify_invariants(&events, &baselines)
            .unwrap_or_else(|e| panic!("trial {trial} failed invariants: {e}"));
    }
}

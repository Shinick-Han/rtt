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
            CaptionEvent::Status(_) | CaptionEvent::AudioBilled { .. } => {}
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
        ("synthetic_04_burst_triggers", vec![]),
        ("synthetic_05_close_settle", vec![]),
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

#[test]
#[ignore = "prints poll latency and burst metrics for before/after comparison"]
fn bench_poll_metrics() {
    use std::time::Instant;

    // 1. Measure synthetic_04_burst_triggers.
    let s4_path = fixtures_dir().join("synthetic_04_burst_triggers.snapshots.jsonl");
    let s4_snaps = load_snapshots_file(&s4_path).expect("load s4");
    let mut seg4 = Segmenter::new();
    let mut s4_closed = 0usize;
    let mut s4_bursts_gt3 = 0usize;
    let mut s4_reopens = 0usize;
    let mut s4_dups_30s = 0usize;
    let mut last_phase: HashMap<u64, Phase> = HashMap::new();
    let mut seen_closed: HashMap<String, (u64, i64)> = HashMap::new();
    let mut seen_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();

    for snap in &s4_snaps {
        let at = Timestamp::from_millis(FIXTURE_BASE_TS_MS + snap.t_ms as i64);
        let updates = seg4.push_snapshot(&snap.text, at);
        let mut new_in_poll = 0usize;
        for u in &updates {
            if seen_ids.insert(u.id.0) {
                new_in_poll += 1;
            }
            if let Some(&prev) = last_phase.get(&u.id.0) {
                if prev == Phase::Closed && u.phase == Phase::Open {
                    s4_reopens += 1;
                }
            }
            last_phase.insert(u.id.0, u.phase);
            if u.phase == Phase::Closed {
                s4_closed += 1;
                let key = u.text.to_ascii_lowercase();
                if key.len() > 8 {
                    if let Some(&(prev_id, prev_t)) = seen_closed.get(&key) {
                        if prev_id != u.id.0 && (at.as_millis() - prev_t) <= 30_000 {
                            s4_dups_30s += 1;
                        }
                    }
                }
                seen_closed.insert(key, (u.id.0, at.as_millis()));
            }
        }
        // Ignore the initial seed snapshot at t_ms=100 that populates 14 sentences at once.
        if snap.t_ms > 100 && new_in_poll > 3 {
            s4_bursts_gt3 += 1;
        }
    }
    println!(
        "S4_METRICS: total_ids={} closed_events={} bursts_gt3={} dups_30s={} reopens={}",
        seen_ids.len(),
        s4_closed,
        s4_bursts_gt3,
        s4_dups_30s,
        s4_reopens
    );

    // 2. Measure 2,000 realistic 50ms polls over a 25-sentence rolling window (~100s broadcast).
    let mut window: Vec<String> = (1..=20)
        .map(|i| format!("Sentence number {i:03} discusses the current project milestone clearly."))
        .collect();
    let mut snapshots: Vec<(u64, String)> = Vec::with_capacity(2_000);
    let mut next_sent = 21usize;
    let mut growing_words = 0usize;
    let mut current_open = String::new();

    for tick in 0..2_000u64 {
        let t_ms = tick * 50;
        if tick > 0 && tick % 3 != 0 {
            // Unchanged poll (~66% of 50ms polls in real speech).
            let prev = snapshots.last().map(|s| s.1.clone()).unwrap_or_default();
            snapshots.push((t_ms, prev));
            continue;
        }
        // Every 60 ticks (~3s), inject a realistic Live Captions structural event.
        if tick > 0 && tick % 180 == 0 && window.len() >= 10 {
            // Merge last two closed sentences while an open sentence follows.
            let b = window.pop().unwrap();
            let a = window.pop().unwrap();
            let merged = format!("{}, {}", a.trim_end_matches('.'), b.to_ascii_lowercase());
            window.push(merged);
        } else if tick > 0 && tick % 180 == 60 && window.len() >= 10 {
            // Clipped leading fragment at top of scrolling window.
            window[0] = "It's.".to_string();
        } else if tick > 0 && tick % 180 == 120 && window.len() >= 10 {
            // Interior split in frozen middle.
            let mid = window.len() / 2;
            window.insert(mid, format!("Inserted split clause at tick {tick}."));
        } else if growing_words < 6 {
            growing_words += 1;
            if !current_open.is_empty() {
                current_open.push(' ');
            }
            current_open.push_str(&format!("word{next_sent}_{growing_words}"));
        } else {
            current_open.push('.');
            window.push(std::mem::take(&mut current_open));
            growing_words = 0;
            next_sent += 1;
            while window.len() > 24 {
                window.remove(0);
            }
        }

        let mut buf = window.join(" ");
        if !current_open.is_empty() {
            buf.push(' ');
            buf.push_str(&current_open);
        }
        snapshots.push((t_ms, buf));
    }

    let mut seg = Segmenter::with_initial_snapshot(&snapshots[0].1);
    let mut latencies_ns: Vec<u64> = Vec::with_capacity(snapshots.len());
    let mut b_closed = 0usize;
    let mut b_bursts = 0usize;
    let mut b_dups = 0usize;
    let mut b_reopens = 0usize;
    let mut b_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut b_last_phase: HashMap<u64, Phase> = HashMap::new();
    let mut b_seen_closed: HashMap<String, (u64, i64)> = HashMap::new();

    for (t_ms, text) in &snapshots {
        let at = Timestamp::from_millis(FIXTURE_BASE_TS_MS + *t_ms as i64);
        let t0 = Instant::now();
        let updates = seg.push_snapshot(text, at);
        latencies_ns.push(t0.elapsed().as_nanos() as u64);

        let mut new_in_poll = 0usize;
        for u in &updates {
            if b_ids.insert(u.id.0) {
                new_in_poll += 1;
            }
            if let Some(&prev) = b_last_phase.get(&u.id.0) {
                if prev == Phase::Closed && u.phase == Phase::Open {
                    b_reopens += 1;
                }
            }
            b_last_phase.insert(u.id.0, u.phase);
            if u.phase == Phase::Closed {
                b_closed += 1;
                let key = u.text.to_ascii_lowercase();
                if key.len() > 8 {
                    if let Some(&(prev_id, prev_t)) = b_seen_closed.get(&key) {
                        if prev_id != u.id.0 && (at.as_millis() - prev_t) <= 30_000 {
                            b_dups += 1;
                        }
                    }
                }
                b_seen_closed.insert(key, (u.id.0, at.as_millis()));
            }
        }
        if new_in_poll > 3 {
            b_bursts += 1;
        }
    }

    latencies_ns.sort_unstable();
    let avg_us = (latencies_ns.iter().map(|&v| u128::from(v)).sum::<u128>() as f64
        / latencies_ns.len() as f64)
        / 1000.0;
    let p95_us = latencies_ns[(latencies_ns.len() * 95) / 100] as f64 / 1000.0;
    let max_us = *latencies_ns.last().unwrap_or(&0) as f64 / 1000.0;
    println!(
        "BENCH_2000: polls={} total_ids={} closed={} bursts_gt3={} dups_30s={} reopens={} avg_us={:.2} p95_us={:.2} max_us={:.2}",
        snapshots.len(),
        b_ids.len(),
        b_closed,
        b_bursts,
        b_dups,
        b_reopens,
        avg_us,
        p95_us,
        max_us
    );
}

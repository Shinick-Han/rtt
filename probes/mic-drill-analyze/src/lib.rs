#![forbid(unsafe_code)]

//! Offline analyzer and parameter grid search for P-2 mic-drill recordings (`mic-plan` 3.4 & 4.1).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;

use rtt_captions::similarity;
use rtt_core::{SentenceId, SentenceUpdate, Speaker, Timestamp};
use rtt_pipeline::speaker::{attribution_window, judge};
use rtt_session_core::{Activity, CaptureSource, SpeakerParams};
use serde::Deserialize;

/// Frame duration in milliseconds recorded by `WasapiActivityMeter` (AU-2 / 3.4).
pub const ACTIVITY_FRAME_MS: i64 = 20;

/// Minimum text similarity threshold for aligning captions to script turns (4.1 P-2).
pub const ALIGN_SIMILARITY_THRESHOLD: f64 = 0.6;

/// Parameter grid specified in `docs/mic-plan.md` 4.1 P-2.
pub const GRID_LAG_MIN_MS: &[u64] = &[200, 300, 500];
pub const GRID_LAG_MAX_MS: &[u64] = &[1_200, 1_500, 1_800, 2_500];
pub const GRID_DOMINANCE: &[f32] = &[1.5, 2.0, 3.0];
pub const GRID_MIN_VOICED_MS: &[u64] = &[200, 300, 500];
pub const GRID_FLOOR_MARGIN_DB: &[f32] = &[9.0, 12.0, 15.0];

/// Errors encountered while loading or analyzing a drill directory.
#[derive(Debug)]
pub enum AnalyzeError {
    Io {
        file: String,
        source: std::io::Error,
    },
    Parse {
        file: String,
        line: Option<usize>,
        message: String,
    },
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { file, source } => write!(f, "failed to read {file}: {source}"),
            Self::Parse {
                file,
                line: Some(line),
                message,
            } => write!(f, "failed to parse {file} line {line}: {message}"),
            Self::Parse {
                file,
                line: None,
                message,
            } => write!(f, "failed to parse {file}: {message}"),
        }
    }
}

impl std::error::Error for AnalyzeError {}

/// Single turn entry from `script.json` (3.4).
#[derive(Debug, Clone, Deserialize)]
pub struct ScriptTurn {
    pub turn: u32,
    pub speaker: Speaker,
    pub kind: String,
    pub text: String,
}

/// Measured timing entry from `turns.jsonl` (3.4).
#[derive(Debug, Clone, Deserialize)]
pub struct TurnTiming {
    pub turn: u32,
    pub speaker: Speaker,
    pub start: i64,
    pub end: i64,
}

/// One 20ms activity frame from `activity.jsonl` (3.4).
#[derive(Debug, Clone)]
pub struct ActivityFrame {
    pub source: CaptureSource,
    /// Frame end timestamp in milliseconds.
    pub at: i64,
    pub rms_db: f32,
    pub floor_db: f32,
    pub recorded_voiced: bool,
}

#[derive(Debug, Deserialize)]
struct RawActivityFrame {
    source: String,
    at: i64,
    rms_db: f32,
    floor_db: f32,
    #[serde(default)]
    voiced: bool,
}

fn parse_capture_source(raw: &str) -> Option<CaptureSource> {
    match raw {
        "system-output" | "SystemOutput" | "system_output" => Some(CaptureSource::SystemOutput),
        "microphone" | "Microphone" => Some(CaptureSource::Microphone),
        _ => None,
    }
}

/// Aggregated caption sentence reconstructed from `captions.jsonl` per SP-2.
#[derive(Debug, Clone)]
pub struct CaptionSentence {
    pub id: SentenceId,
    pub first_at: Timestamp,
    pub last_growth_at: Timestamp,
    pub text: String,
}

/// Loaded drill dataset from a 3.4 directory.
#[derive(Debug, Clone)]
pub struct DrillDataset {
    pub script: Vec<ScriptTurn>,
    pub timings: HashMap<u32, TurnTiming>,
    pub system_frames: Vec<ActivityFrame>,
    pub mic_frames: Vec<ActivityFrame>,
    pub sentences: Vec<CaptionSentence>,
    pub meta: Option<serde_json::Value>,
}

/// Alignment classification for a caption sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SentenceAlignment {
    /// Matched to a single script turn.
    Single { turn: u32 },
    /// Spanned two or more consecutive script turns ("합쳐짐").
    Merged { turns: Vec<u32> },
    /// Did not reach the 0.6 similarity threshold for any turn or consecutive span.
    Unmatched,
}

/// Aligned caption sentence ready for evaluation.
#[derive(Debug, Clone)]
pub struct AlignedSentence {
    pub sentence: CaptionSentence,
    pub alignment: SentenceAlignment,
}

/// Accuracy counter for one turn kind (`normal`, `quick`, `backchannel`, `overlap`, etc.).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KindAccuracy {
    pub correct: usize,
    pub total: usize,
    pub unknown: usize,
}

impl KindAccuracy {
    #[must_use]
    pub fn ratio(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.correct as f64 / self.total as f64
        }
    }
}

/// Latency distribution summary (`first_at - turn.start` in ms).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencySummary {
    pub count: usize,
    pub p5_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
}

/// Evaluation metrics for a single [`SpeakerParams`] configuration.
#[derive(Debug, Clone)]
pub struct EvalMetrics {
    pub params: SpeakerParams,
    pub overall: KindAccuracy,
    pub by_kind: BTreeMap<String, KindAccuracy>,
    pub missing_me_turns: usize,
    pub missing_me_normal_turns: usize,
    pub merged_sentences: usize,
    pub unmatched_sentences: usize,
}

/// Full analysis report combining alignment statistics, default evaluation, and grid search best.
#[derive(Debug, Clone)]
pub struct AnalysisReport {
    pub total_script_turns: usize,
    pub total_caption_sentences: usize,
    pub aligned_single_sentences: usize,
    pub merged_sentences: usize,
    pub unmatched_sentences: usize,
    pub missing_me_turns: usize,
    pub missing_me_normal_turns: usize,
    pub latency: Option<LatencySummary>,
    pub default_eval: EvalMetrics,
    pub best_eval: EvalMetrics,
    pub grid_size: usize,
}

/// Loads a 3.4 drill directory from disk.
pub fn load_drill_dir(dir: &Path) -> Result<DrillDataset, AnalyzeError> {
    let script_path = dir.join("script.json");
    let script_raw = fs::read_to_string(&script_path).map_err(|source| AnalyzeError::Io {
        file: "script.json".to_string(),
        source,
    })?;
    let script: Vec<ScriptTurn> =
        serde_json::from_str(&script_raw).map_err(|e| AnalyzeError::Parse {
            file: "script.json".to_string(),
            line: None,
            message: e.to_string(),
        })?;

    let timings_path = dir.join("turns.jsonl");
    let timings_raw = fs::read_to_string(&timings_path).map_err(|source| AnalyzeError::Io {
        file: "turns.jsonl".to_string(),
        source,
    })?;
    let mut timings = HashMap::new();
    for (idx, line) in timings_raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let timing: TurnTiming =
            serde_json::from_str(trimmed).map_err(|e| AnalyzeError::Parse {
                file: "turns.jsonl".to_string(),
                line: Some(idx + 1),
                message: e.to_string(),
            })?;
        timings.insert(timing.turn, timing);
    }

    let activity_path = dir.join("activity.jsonl");
    let activity_raw = fs::read_to_string(&activity_path).map_err(|source| AnalyzeError::Io {
        file: "activity.jsonl".to_string(),
        source,
    })?;
    let mut system_frames = Vec::new();
    let mut mic_frames = Vec::new();
    for (idx, line) in activity_raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let raw: RawActivityFrame =
            serde_json::from_str(trimmed).map_err(|e| AnalyzeError::Parse {
                file: "activity.jsonl".to_string(),
                line: Some(idx + 1),
                message: e.to_string(),
            })?;
        let source = parse_capture_source(&raw.source).ok_or_else(|| AnalyzeError::Parse {
            file: "activity.jsonl".to_string(),
            line: Some(idx + 1),
            message: format!("unknown capture source {:?}", raw.source),
        })?;
        let frame = ActivityFrame {
            source,
            at: raw.at,
            rms_db: raw.rms_db,
            floor_db: raw.floor_db,
            recorded_voiced: raw.voiced,
        };
        match source {
            CaptureSource::SystemOutput => system_frames.push(frame),
            CaptureSource::Microphone => mic_frames.push(frame),
        }
    }
    system_frames.sort_by_key(|f| f.at);
    mic_frames.sort_by_key(|f| f.at);

    let captions_path = dir.join("captions.jsonl");
    let captions_raw = fs::read_to_string(&captions_path).map_err(|source| AnalyzeError::Io {
        file: "captions.jsonl".to_string(),
        source,
    })?;
    let mut updates = Vec::new();
    for (idx, line) in captions_raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let update: SentenceUpdate =
            serde_json::from_str(trimmed).map_err(|e| AnalyzeError::Parse {
                file: "captions.jsonl".to_string(),
                line: Some(idx + 1),
                message: e.to_string(),
            })?;
        updates.push(update);
    }
    let sentences = reconstruct_sentences(&updates);

    let meta_path = dir.join("meta.json");
    let meta = if meta_path.exists() {
        let raw = fs::read_to_string(&meta_path).map_err(|source| AnalyzeError::Io {
            file: "meta.json".to_string(),
            source,
        })?;
        let val: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| AnalyzeError::Parse {
                file: "meta.json".to_string(),
                line: None,
                message: e.to_string(),
            })?;
        Some(val)
    } else {
        None
    };

    Ok(DrillDataset {
        script,
        timings,
        system_frames,
        mic_frames,
        sentences,
        meta,
    })
}

/// Reconstructs per-sentence `first_at`, `last_growth_at`, and final text from raw updates (SP-2).
#[must_use]
pub fn reconstruct_sentences(updates: &[SentenceUpdate]) -> Vec<CaptionSentence> {
    let mut order: Vec<SentenceId> = Vec::new();
    let mut map: HashMap<SentenceId, CaptionSentence> = HashMap::new();

    for update in updates {
        if let Some(entry) = map.get_mut(&update.id) {
            if entry.text != update.text {
                entry.text = update.text.clone();
                entry.last_growth_at = update.at;
            }
        } else {
            order.push(update.id);
            map.insert(
                update.id,
                CaptionSentence {
                    id: update.id,
                    first_at: update.at,
                    last_growth_at: update.at,
                    text: update.text.clone(),
                },
            );
        }
    }

    order
        .into_iter()
        .filter_map(|id| map.remove(&id))
        .filter(|s| !s.text.trim().is_empty())
        .collect()
}

/// Aligns caption sentences against script turns using `rtt_captions::similarity >= 0.6`.
///
/// Detects captions that merge two or more consecutive script turns as [`SentenceAlignment::Merged`].
#[must_use]
pub fn align_sentences(dataset: &DrillDataset) -> Vec<AlignedSentence> {
    let mut aligned = Vec::with_capacity(dataset.sentences.len());

    for sentence in &dataset.sentences {
        let mut best_single: Option<(u32, f64, i64)> = None;
        for turn in &dataset.script {
            let sim = similarity(&sentence.text, &turn.text);
            if sim >= ALIGN_SIMILARITY_THRESHOLD {
                let time_dist = dataset
                    .timings
                    .get(&turn.turn)
                    .map(|t| (sentence.first_at.as_millis() - t.start).abs())
                    .unwrap_or(i64::MAX);
                let replace = match best_single {
                    None => true,
                    Some((_, best_sim, best_dist)) => {
                        sim > best_sim + 1e-9
                            || ((sim - best_sim).abs() <= 1e-9 && time_dist < best_dist)
                    }
                };
                if replace {
                    best_single = Some((turn.turn, sim, time_dist));
                }
            }
        }

        // Check consecutive spans of 2..=3 turns for merged sentences ("합쳐짐").
        let mut best_merged: Option<(Vec<u32>, f64)> = None;
        let n = dataset.script.len();
        for start in 0..n {
            for span_len in 2..=3 {
                let end = start + span_len;
                if end > n {
                    break;
                }
                let joined = dataset.script[start..end]
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let sim = similarity(&sentence.text, &joined);
                if sim >= ALIGN_SIMILARITY_THRESHOLD {
                    let replace = match &best_merged {
                        None => true,
                        Some((_, best_sim)) => sim > *best_sim + 1e-9,
                    };
                    if replace {
                        let turns = dataset.script[start..end].iter().map(|t| t.turn).collect();
                        best_merged = Some((turns, sim));
                    }
                }
            }
        }

        // Also detect merged sentences when sub-clauses independently match >= 2 distinct turns.
        let clause_turns = matched_turns_by_clause(&sentence.text, &dataset.script);

        let alignment = match (best_single, best_merged) {
            (Some((_, single_sim, _)), Some((merged_turns, merged_sim)))
                if merged_sim > single_sim + 0.05 =>
            {
                SentenceAlignment::Merged {
                    turns: merged_turns,
                }
            }
            (None, Some((merged_turns, _))) => SentenceAlignment::Merged {
                turns: merged_turns,
            },
            (Some((turn, _, _)), _) if clause_turns.len() <= 1 => {
                SentenceAlignment::Single { turn }
            }
            (_, _) if clause_turns.len() >= 2 => SentenceAlignment::Merged {
                turns: clause_turns,
            },
            (Some((turn, _, _)), _) => SentenceAlignment::Single { turn },
            (None, None) => SentenceAlignment::Unmatched,
        };

        aligned.push(AlignedSentence {
            sentence: sentence.clone(),
            alignment,
        });
    }

    aligned
}

fn matched_turns_by_clause(text: &str, script: &[ScriptTurn]) -> Vec<u32> {
    let mut clauses = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        if matches!(ch, '.' | '?' | '!') {
            let end = idx + ch.len_utf8();
            let piece = text[start..end].trim();
            if !piece.is_empty() {
                clauses.push(piece);
            }
            start = end;
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        clauses.push(tail);
    }
    if clauses.len() < 2 {
        return Vec::new();
    }

    let mut matched = Vec::new();
    for clause in clauses {
        let mut best: Option<(u32, f64)> = None;
        for turn in script {
            let sim = similarity(clause, &turn.text);
            if sim >= ALIGN_SIMILARITY_THRESHOLD {
                let replace = match best {
                    None => true,
                    Some((_, b)) => sim > b + 1e-9,
                };
                if replace {
                    best = Some((turn.turn, sim));
                }
            }
        }
        if let Some((turn, _)) = best {
            if !matched.contains(&turn) {
                matched.push(turn);
            }
        }
    }
    matched
}

/// Computes `Activity { voiced_ms, covered_ms }` over `[from, to)` from sorted 20ms frames,
/// recomputing `voiced` per AU-2 (`rms_db >= max(floor_db + floor_margin_db, abs_floor_db)`).
#[must_use]
pub fn compute_activity(
    frames: &[ActivityFrame],
    from: Timestamp,
    to: Timestamp,
    params: &SpeakerParams,
) -> Activity {
    let from_ms = from.as_millis();
    let to_ms = to.as_millis();
    if to_ms <= from_ms || frames.is_empty() {
        return Activity::default();
    }

    // First frame whose end (`at`) is strictly greater than `from_ms`.
    let start_idx = frames.partition_point(|f| f.at <= from_ms);
    let mut covered_ms = 0u64;
    let mut voiced_ms = 0u64;

    for frame in &frames[start_idx..] {
        let f_start = frame.at.saturating_sub(ACTIVITY_FRAME_MS);
        let f_end = frame.at;
        if f_start >= to_ms {
            break;
        }
        let ov_start = f_start.max(from_ms);
        let ov_end = f_end.min(to_ms);
        if ov_end > ov_start {
            let overlap = (ov_end - ov_start) as u64;
            covered_ms = covered_ms.saturating_add(overlap);
            let threshold = (frame.floor_db + params.floor_margin_db).max(params.abs_floor_db);
            if frame.rms_db >= threshold {
                voiced_ms = voiced_ms.saturating_add(overlap);
            }
        }
    }

    Activity {
        voiced_ms,
        covered_ms,
    }
}

/// Evaluates one `SpeakerParams` setting across all single-turn aligned sentences.
#[must_use]
pub fn evaluate_params(
    dataset: &DrillDataset,
    aligned: &[AlignedSentence],
    params: SpeakerParams,
) -> EvalMetrics {
    let turn_map: HashMap<u32, &ScriptTurn> = dataset.script.iter().map(|t| (t.turn, t)).collect();
    let mut by_kind: BTreeMap<String, KindAccuracy> = BTreeMap::new();
    for turn in &dataset.script {
        by_kind.entry(turn.kind.clone()).or_default();
    }

    let mut overall = KindAccuracy::default();
    let mut covered_turns: HashSet<u32> = HashSet::new();
    let mut merged_sentences = 0usize;
    let mut unmatched_sentences = 0usize;

    for item in aligned {
        match &item.alignment {
            SentenceAlignment::Single { turn } => {
                covered_turns.insert(*turn);
                if let Some(script_turn) = turn_map.get(turn) {
                    let predicted = match attribution_window(
                        item.sentence.first_at,
                        item.sentence.last_growth_at,
                        &params,
                    ) {
                        Some((from, to, window_ms)) => {
                            let s = compute_activity(&dataset.system_frames, from, to, &params);
                            let m = compute_activity(&dataset.mic_frames, from, to, &params);
                            judge(window_ms, s, m, &params)
                        }
                        None => Speaker::Unknown,
                    };

                    let kind_acc = by_kind.entry(script_turn.kind.clone()).or_default();
                    kind_acc.total += 1;
                    overall.total += 1;
                    if predicted == Speaker::Unknown {
                        kind_acc.unknown += 1;
                        overall.unknown += 1;
                    }
                    // Spec 4.1: Unknown counts as wrong.
                    if predicted == script_turn.speaker && predicted != Speaker::Unknown {
                        kind_acc.correct += 1;
                        overall.correct += 1;
                    }
                }
            }
            SentenceAlignment::Merged { turns } => {
                merged_sentences += 1;
                for t in turns {
                    covered_turns.insert(*t);
                }
            }
            SentenceAlignment::Unmatched => {
                unmatched_sentences += 1;
            }
        }
    }

    let missing_me_turns = dataset
        .script
        .iter()
        .filter(|t| t.speaker == Speaker::Me && !covered_turns.contains(&t.turn))
        .count();
    let missing_me_normal_turns = dataset
        .script
        .iter()
        .filter(|t| {
            t.speaker == Speaker::Me && t.kind == "normal" && !covered_turns.contains(&t.turn)
        })
        .count();

    EvalMetrics {
        params,
        overall,
        by_kind,
        missing_me_turns,
        missing_me_normal_turns,
        merged_sentences,
        unmatched_sentences,
    }
}

/// Computes `p5 / p50 / p95` latency (`first_at - turn.start`) across aligned single-turn captions.
#[must_use]
pub fn compute_latency_summary(
    dataset: &DrillDataset,
    aligned: &[AlignedSentence],
) -> Option<LatencySummary> {
    let mut latencies: Vec<i64> = aligned
        .iter()
        .filter_map(|item| match item.alignment {
            SentenceAlignment::Single { turn } => dataset
                .timings
                .get(&turn)
                .map(|timing| item.sentence.first_at.as_millis() - timing.start),
            _ => None,
        })
        .collect();

    if latencies.is_empty() {
        return None;
    }
    latencies.sort_unstable();

    Some(LatencySummary {
        count: latencies.len(),
        p5_ms: percentile(&latencies, 0.05),
        p50_ms: percentile(&latencies, 0.50),
        p95_ms: percentile(&latencies, 0.95),
    })
}

fn percentile(sorted: &[i64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0] as f64;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    let v_lo = sorted[lo] as f64;
    let v_hi = sorted[hi] as f64;
    v_lo + (v_hi - v_lo) * frac
}

/// Runs alignment, default evaluation, and the full 4.1 P-2 parameter grid search.
#[must_use]
pub fn analyze_dataset(dataset: &DrillDataset) -> AnalysisReport {
    let aligned = align_sentences(dataset);
    let latency = compute_latency_summary(dataset, &aligned);

    let default_params = SpeakerParams::default();
    let default_eval = evaluate_params(dataset, &aligned, default_params);

    let mut best_eval = default_eval.clone();
    let mut grid_size = 0usize;

    for &lag_min_ms in GRID_LAG_MIN_MS {
        for &lag_max_ms in GRID_LAG_MAX_MS {
            if lag_max_ms <= lag_min_ms {
                continue;
            }
            for &dominance in GRID_DOMINANCE {
                for &min_voiced_ms in GRID_MIN_VOICED_MS {
                    for &floor_margin_db in GRID_FLOOR_MARGIN_DB {
                        grid_size += 1;
                        let candidate = SpeakerParams {
                            lag_min_ms,
                            lag_max_ms,
                            dominance,
                            min_voiced_ms,
                            floor_margin_db,
                            abs_floor_db: default_params.abs_floor_db,
                            translate_me: default_params.translate_me,
                        };
                        let eval = evaluate_params(dataset, &aligned, candidate);
                        if is_better_eval(&eval, &best_eval) {
                            best_eval = eval;
                        }
                    }
                }
            }
        }
    }

    let aligned_single_sentences = aligned
        .iter()
        .filter(|a| matches!(a.alignment, SentenceAlignment::Single { .. }))
        .count();

    AnalysisReport {
        total_script_turns: dataset.script.len(),
        total_caption_sentences: dataset.sentences.len(),
        aligned_single_sentences,
        merged_sentences: default_eval.merged_sentences,
        unmatched_sentences: default_eval.unmatched_sentences,
        missing_me_turns: default_eval.missing_me_turns,
        missing_me_normal_turns: default_eval.missing_me_normal_turns,
        latency,
        default_eval,
        best_eval,
        grid_size,
    }
}

fn is_better_eval(cand: &EvalMetrics, best: &EvalMetrics) -> bool {
    let cand_normal = cand
        .by_kind
        .get("normal")
        .copied()
        .unwrap_or_default()
        .ratio();
    let best_normal = best
        .by_kind
        .get("normal")
        .copied()
        .unwrap_or_default()
        .ratio();
    if (cand_normal - best_normal).abs() > 1e-9 {
        return cand_normal > best_normal;
    }

    let cand_overall = cand.overall.ratio();
    let best_overall = best.overall.ratio();
    if (cand_overall - best_overall).abs() > 1e-9 {
        return cand_overall > best_overall;
    }

    // Tie-break: fewer Unknowns overall.
    cand.overall.unknown < best.overall.unknown
}

/// Formats an [`AnalysisReport`] without printing any raw caption text (C-SEC-4).
#[must_use]
pub fn format_report(report: &AnalysisReport) -> String {
    let mut out = String::new();
    out.push_str("=== mic-drill-analyze ===\n");
    out.push_str(&format!(
        "Script turns: {} | Caption sentences: {} (single={}, merged={}, unmatched={})\n",
        report.total_script_turns,
        report.total_caption_sentences,
        report.aligned_single_sentences,
        report.merged_sentences,
        report.unmatched_sentences,
    ));
    out.push_str(&format!(
        "Missing me turns: {} (normal missing me turns: {})\n",
        report.missing_me_turns, report.missing_me_normal_turns
    ));
    match report.latency {
        Some(lat) => out.push_str(&format!(
            "Latency (n={}): p5={:.1}ms p50={:.1}ms p95={:.1}ms\n",
            lat.count, lat.p5_ms, lat.p50_ms, lat.p95_ms
        )),
        None => out.push_str("Latency: N/A (no aligned timed turns)\n"),
    }

    out.push_str("\n[Default SpeakerParams]\n");
    append_eval(&mut out, &report.default_eval);

    out.push_str(&format!(
        "\n[Best Grid SpeakerParams (searched {} combinations)]\n",
        report.grid_size
    ));
    append_eval(&mut out, &report.best_eval);

    out
}

fn append_eval(out: &mut String, eval: &EvalMetrics) {
    let p = &eval.params;
    out.push_str(&format!(
        "params: lag_min_ms={} lag_max_ms={} dominance={:.1} min_voiced_ms={} floor_margin_db={:.1} abs_floor_db={:.1}\n",
        p.lag_min_ms,
        p.lag_max_ms,
        p.dominance,
        p.min_voiced_ms,
        p.floor_margin_db,
        p.abs_floor_db
    ));
    out.push_str(&format!(
        "overall: {}/{} ({:.1}%, unknown={})\n",
        eval.overall.correct,
        eval.overall.total,
        eval.overall.ratio() * 100.0,
        eval.overall.unknown
    ));
    for (kind, acc) in &eval.by_kind {
        out.push_str(&format!(
            "  kind={:<12} {}/{} ({:.1}%, unknown={})\n",
            kind,
            acc.correct,
            acc.total,
            acc.ratio() * 100.0,
            acc.unknown
        ));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use rtt_core::Phase;

    use super::*;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "rtt_mic_drill_analyze_{tag}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_synthetic_drill(dir: &Path, speech_margin_db: f32, caption_lag_ms: i64) {
        let script = serde_json::json!([
            {"turn": 1, "speaker": "them", "kind": "normal", "text": "Hey, welcome back to the stream. How was your weekend?"},
            {"turn": 2, "speaker": "me", "kind": "normal", "text": "It was pretty good. I finally finished that new game."},
            {"turn": 3, "speaker": "them", "kind": "quick", "text": "Too easy? I died like ten times on that boss."},
            {"turn": 4, "speaker": "me", "kind": "quick", "text": "Maybe you just need a better build."},
            {"turn": 5, "speaker": "me", "kind": "backchannel", "text": "Yeah."},
            {"turn": 6, "speaker": "them", "kind": "overlap", "text": "No pressure, we can always find another player."},
            {"turn": 7, "speaker": "me", "kind": "overlap", "text": "Let me get back to you by Wednesday."},
            {"turn": 8, "speaker": "me", "kind": "normal", "text": "This turn never appears in captions."}
        ]);
        fs::write(
            dir.join("script.json"),
            serde_json::to_string_pretty(&script).expect("serialize script"),
        )
        .expect("write script");

        let turns_lines = [
            r#"{"turn":1,"speaker":"them","start":1000,"end":3000}"#,
            r#"{"turn":2,"speaker":"me","start":5000,"end":7000}"#,
            r#"{"turn":3,"speaker":"them","start":8500,"end":10000}"#,
            r#"{"turn":4,"speaker":"me","start":10300,"end":11800}"#,
            r#"{"turn":5,"speaker":"me","start":13500,"end":14100}"#,
            r#"{"turn":6,"speaker":"them","start":16000,"end":18500}"#,
            r#"{"turn":7,"speaker":"me","start":17500,"end":19500}"#,
            r#"{"turn":8,"speaker":"me","start":22000,"end":24000}"#,
        ];
        fs::write(dir.join("turns.jsonl"), turns_lines.join("\n") + "\n").expect("write turns");

        // Build 20ms activity frames covering 0..25000ms for both sources.
        let active_sys = [(1000, 3000), (8500, 10000), (16000, 18500)];
        let active_mic = [(5000, 7000), (10300, 11800), (13500, 14100), (17500, 19500)];
        let floor_db = -60.0_f32;
        let speech_db = floor_db + speech_margin_db;
        let mut activity_lines = Vec::new();

        for end_ms in (20..=25_000).step_by(20) {
            let start_ms = end_ms - 20;
            let sys_on = active_sys
                .iter()
                .any(|&(a, b)| start_ms >= a && end_ms <= b);
            let mic_on = active_mic
                .iter()
                .any(|&(a, b)| start_ms >= a && end_ms <= b);
            let sys_rms = if sys_on { speech_db } else { -62.0 };
            let mic_rms = if mic_on { speech_db } else { -62.0 };
            activity_lines.push(format!(
                r#"{{"source":"system-output","at":{end_ms},"rms_db":{sys_rms:.1},"floor_db":{floor_db:.1},"voiced":{sys_on}}}"#
            ));
            activity_lines.push(format!(
                r#"{{"source":"microphone","at":{end_ms},"rms_db":{mic_rms:.1},"floor_db":{floor_db:.1},"voiced":{mic_on}}}"#
            ));
        }
        fs::write(dir.join("activity.jsonl"), activity_lines.join("\n") + "\n")
            .expect("write activity");

        // Emit captions:
        // - Turn 1 (normal, them): partial + closed
        // - Turn 2 (normal, me): closed
        // - Turns 3 + 4 merged into one sentence ("합쳐짐")
        // - Turn 5 (backchannel, me): closed
        // - Turn 6 (overlap, them): closed
        // - Turn 7 (overlap, me): closed
        // - Turn 8 (normal, me): omitted -> counted as missing me turn
        let updates = [
            SentenceUpdate {
                id: SentenceId(1),
                text: "Hey, welcome back to the stream.".to_string(),
                phase: Phase::Open,
                at: Timestamp::from_millis(1000 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(1),
                text: "Hey, welcome back to the stream. How was your weekend?".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(3000 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(2),
                text: "It was pretty good. I finally finished that new game.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(5000 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(3),
                text: "Too easy? I died like ten times on that boss. Maybe you just need a better build.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(8500 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(4),
                text: "Yeah.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(13500 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(5),
                text: "No pressure, we can always find another player.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(16000 + caption_lag_ms),
            },
            SentenceUpdate {
                id: SentenceId(6),
                text: "Let me get back to you by Wednesday.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(17500 + caption_lag_ms),
            },
        ];
        let cap_lines: Vec<String> = updates
            .iter()
            .map(|u| serde_json::to_string(u).expect("serialize update"))
            .collect();
        fs::write(dir.join("captions.jsonl"), cap_lines.join("\n") + "\n").expect("write captions");

        fs::write(dir.join("meta.json"), r#"{"commit":"synthetic"}"#).expect("write meta");
    }

    #[test]
    fn rt4_analyzes_synthetic_drill_alignment_merges_latency_and_grid_search() {
        let dir = TempDir::new("synthetic");
        // Use margin 10.5 dB above floor (-70 -> -59.5 dB):
        // Default floor_margin_db=12.0 requires >= -58.0 -> default sees 0 voiced (0% accuracy).
        // Grid search includes floor_margin_db=9.0 -> requires >= -61.0 -> recovers high accuracy!
        write_synthetic_drill(&dir.0, 10.5, 900);

        let dataset = load_drill_dir(&dir.0).expect("load drill");
        let report = analyze_dataset(&dataset);

        assert_eq!(report.total_script_turns, 8);
        assert_eq!(report.total_caption_sentences, 6);
        assert_eq!(
            report.merged_sentences, 1,
            "turns 3+4 should be detected as merged"
        );
        assert_eq!(report.aligned_single_sentences, 5);
        assert_eq!(report.unmatched_sentences, 0);
        assert_eq!(report.missing_me_turns, 1, "turn 8 missing");
        assert_eq!(report.missing_me_normal_turns, 1, "turn 8 is normal me");
        assert_eq!(report.grid_size, 3 * 4 * 3 * 3 * 3);

        // Latency: all 5 single-turn aligned captions arrived at turn.start + 900ms.
        let lat = report.latency.expect("latency summary");
        assert_eq!(lat.count, 5);
        assert!((lat.p5_ms - 900.0).abs() < 1e-6);
        assert!((lat.p50_ms - 900.0).abs() < 1e-6);
        assert!((lat.p95_ms - 900.0).abs() < 1e-6);

        // Default params miss voiced because 10.5 < 12.0 floor_margin_db -> all Unknown (wrong).
        assert_eq!(report.default_eval.overall.correct, 0);
        assert_eq!(report.default_eval.overall.unknown, 5);

        // Grid search finds floor_margin_db=9.0 and gets 100% on normal + backchannel.
        let best_normal = report
            .best_eval
            .by_kind
            .get("normal")
            .copied()
            .expect("normal");
        assert_eq!(best_normal.total, 2);
        assert_eq!(best_normal.correct, 2);
        assert!((report.best_eval.params.floor_margin_db - 9.0).abs() < 1e-6);

        // Formatted output must not leak caption text.
        let text = format_report(&report);
        assert!(text.contains("Default SpeakerParams"));
        assert!(text.contains("Best Grid SpeakerParams"));
        assert!(!text.contains("welcome back to the stream"));
    }

    #[test]
    fn rt4_recomputes_voiced_and_respects_half_open_window() {
        let params = SpeakerParams {
            floor_margin_db: 9.0,
            abs_floor_db: -65.0,
            ..SpeakerParams::default()
        };
        // Frames cover [1000, 1020), [1020, 1040), [1040, 1060).
        let frames = vec![
            ActivityFrame {
                source: CaptureSource::Microphone,
                at: 1020,
                rms_db: -60.0, // >= max(-70+9, -65) = -61 -> voiced
                floor_db: -70.0,
                recorded_voiced: false, // intentionally inverted to verify recomputation
            },
            ActivityFrame {
                source: CaptureSource::Microphone,
                at: 1040,
                rms_db: -62.0, // < -61 -> unvoiced
                floor_db: -70.0,
                recorded_voiced: true,
            },
            ActivityFrame {
                source: CaptureSource::Microphone,
                at: 1060,
                rms_db: -50.0, // voiced
                floor_db: -70.0,
                recorded_voiced: true,
            },
        ];

        // Window [1010, 1050): 10ms of frame 1 (voiced) + 20ms of frame 2 (unvoiced) + 10ms of frame 3 (voiced).
        let act = compute_activity(
            &frames,
            Timestamp::from_millis(1010),
            Timestamp::from_millis(1050),
            &params,
        );
        assert_eq!(act.covered_ms, 40);
        assert_eq!(act.voiced_ms, 20);
    }
}

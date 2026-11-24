//! Pure snapshot-to-`SentenceUpdate` state machine enforcing invariants S1–S7.

use rtt_core::{Phase, SentenceId, SentenceUpdate, Timestamp};

use crate::preprocess::{
    collapse_whitespace, is_idle_guidance_text, is_same_sentence, is_sentence_terminator,
    preprocess_caption,
};

/// Maximum character count allowed in a single [`SentenceUpdate::text`] (invariant S5).
pub const MAX_SENTENCE_CHARS: usize = 400;

/// Maximum number of recent tracked sentences retained for rolling-window alignment.
const MAX_TRACKED_HISTORY: usize = 64;

#[derive(Debug, Clone)]
struct TrackedSentence {
    id: SentenceId,
    /// Last emitted text (used for S2 deduplication).
    emitted_text: String,
    /// Last emitted phase (used for S2 deduplication).
    emitted_phase: Phase,
    /// Latest observed text at this slot (updated even for frozen slots so alignment remains stable).
    match_text: String,
}

#[derive(Debug, Clone)]
struct BaselineChunk {
    text: String,
    phase: Phase,
}

/// Pure caption sentence segmenter converting rolling Live Captions text snapshots into
/// [`SentenceUpdate`] streams that strictly satisfy invariants S1–S7.
///
/// This type performs no Win32 calls and takes timestamps explicitly as method arguments.
#[derive(Debug, Clone)]
pub struct Segmenter {
    next_id: u64,
    max_emitted_id: u64,
    history: Vec<TrackedSentence>,
    baseline: Vec<BaselineChunk>,
    saw_empty_gap: bool,
    filter_initial_guidance: bool,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Segmenter {
    /// Creates a fresh segmenter with an empty startup baseline.
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: 1,
            max_emitted_id: 0,
            history: Vec::new(),
            baseline: Vec::new(),
            saw_empty_gap: false,
            filter_initial_guidance: true,
        }
    }

    /// Creates a segmenter seeded with text already present in the Live Captions window at
    /// startup so that existing text is suppressed (invariant S7).
    #[must_use]
    pub fn with_initial_snapshot(raw: &str) -> Self {
        let mut seg = Self::new();
        seg.seed_baseline(raw);
        seg
    }

    /// Configures whether known Windows Live Captions idle/setup guidance placeholders are
    /// absorbed into the S7 startup baseline before the first real sentence arrives.
    #[must_use]
    pub fn with_guidance_filter(mut self, enabled: bool) -> Self {
        self.filter_initial_guidance = enabled;
        self
    }

    /// Seeds the S7 startup baseline from an initial raw caption snapshot.
    pub fn seed_baseline(&mut self, raw: &str) {
        let processed = preprocess_caption(raw);
        self.baseline = split_into_chunks(&processed)
            .into_iter()
            .map(|(text, phase)| BaselineChunk { text, phase })
            .collect();
        self.saw_empty_gap = false;
    }

    /// Resets rolling-window alignment after a `Lost -> Ready` reconnect while preserving
    /// monotonic `SentenceId` numbering (S1) and S3 freeze boundaries.
    pub fn reset_for_reconnect(&mut self, initial_raw: &str) {
        self.history.clear();
        self.seed_baseline(initial_raw);
    }

    /// Processes a new raw Live Captions snapshot at timestamp `at` and returns any resulting
    /// [`SentenceUpdate`] events in emission order.
    pub fn push_snapshot(&mut self, raw: &str, at: Timestamp) -> Vec<SentenceUpdate> {
        let processed = preprocess_caption(raw);
        if processed.is_empty() {
            self.saw_empty_gap = true;
            return Vec::new();
        }

        if self.history.is_empty()
            && self.max_emitted_id == 0
            && self.filter_initial_guidance
            && is_idle_guidance_text(raw)
        {
            self.seed_baseline(raw);
            return Vec::new();
        }

        let chunks = split_into_chunks(&processed);
        if chunks.is_empty() {
            self.saw_empty_gap = true;
            return Vec::new();
        }

        let incoming = self.strip_baseline(&chunks);
        if incoming.is_empty() {
            return Vec::new();
        }

        let mut events = Vec::new();
        let allow_unanchored_rewrite = !self.saw_empty_gap;
        self.saw_empty_gap = false;

        if self.history.is_empty() {
            for (text, phase) in incoming {
                events.push(self.emit_new(text, phase, at));
            }
            return events;
        }

        let alignment = align_chunks(&self.history, &incoming, allow_unanchored_rewrite);
        let (start_h, overlap) = match alignment {
            Some((start_h, overlap)) => (start_h, overlap),
            None => (self.history.len(), 0),
        };

        // If an earlier sentence absorbed a previously trailing sentence (for example, when a
        // period was removed between two recent chunks), drop the superseded trailing slots from
        // the alignment view while keeping `next_id` and `max_emitted_id` strictly monotonic.
        if overlap > 0 && overlap == incoming.len() && start_h + overlap < self.history.len() {
            let last_idx = start_h + overlap - 1;
            let last_changed = self.history[last_idx].match_text != incoming[overlap - 1].0
                || self.history[last_idx].emitted_phase != incoming[overlap - 1].1;
            if last_changed {
                self.history.truncate(start_h + overlap);
            }
        }

        // Phase 1: emit updates to existing aligned ids BEFORE allocating any new ids so that
        // `id == max_emitted_id - 1` updates stay strictly inside the S3 window.
        let min_mutable_id = self.max_emitted_id.saturating_sub(1);
        for (offset, (inc_text, inc_phase)) in incoming.iter().take(overlap).enumerate() {
            let slot = &mut self.history[start_h + offset];
            slot.match_text.clone_from(inc_text);

            if slot.emitted_text == *inc_text && slot.emitted_phase == *inc_phase {
                continue;
            }
            if slot.id.0 >= min_mutable_id {
                slot.emitted_text.clone_from(inc_text);
                slot.emitted_phase = *inc_phase;
                events.push(SentenceUpdate {
                    id: slot.id,
                    text: inc_text.clone(),
                    phase: *inc_phase,
                    at,
                });
            }
        }

        // Phase 2: append any new sentences beyond the aligned prefix.
        for (inc_text, inc_phase) in incoming.into_iter().skip(overlap) {
            events.push(self.emit_new(inc_text, inc_phase, at));
        }

        if self.history.len() > MAX_TRACKED_HISTORY {
            let drop_count = self.history.len() - MAX_TRACKED_HISTORY;
            self.history.drain(..drop_count);
        }

        events
    }

    fn emit_new(&mut self, text: String, phase: Phase, at: Timestamp) -> SentenceUpdate {
        let id = SentenceId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.max_emitted_id = self.max_emitted_id.max(id.0);
        self.history.push(TrackedSentence {
            id,
            emitted_text: text.clone(),
            emitted_phase: phase,
            match_text: text.clone(),
        });
        SentenceUpdate {
            id,
            text,
            phase,
            at,
        }
    }

    /// Strips any leading chunks belonging to the S7 startup baseline.
    fn strip_baseline(&mut self, chunks: &[(String, Phase)]) -> Vec<(String, Phase)> {
        if self.baseline.is_empty() {
            return chunks.to_vec();
        }

        // Find the longest suffix of `self.baseline` that matches a prefix of `chunks`.
        let b_len = self.baseline.len();
        let mut best_match = 0usize;
        for start_b in 0..b_len {
            let suffix_len = b_len - start_b;
            if suffix_len > chunks.len() {
                continue;
            }
            let all_match =
                self.baseline[start_b..]
                    .iter()
                    .zip(chunks.iter())
                    .all(|(b_chunk, (c_text, _))| {
                        b_chunk.text == *c_text || is_same_sentence(&b_chunk.text, c_text)
                    });
            if all_match {
                best_match = suffix_len;
                break;
            }
        }

        if best_match > 0 {
            // Update the final baseline chunk if it evolved (e.g. startup open sentence closed).
            if let Some(last_b) = self.baseline.last_mut() {
                if let Some((text, phase)) = chunks.get(best_match - 1) {
                    if last_b.phase == Phase::Open || is_same_sentence(&last_b.text, text) {
                        last_b.text.clone_from(text);
                        last_b.phase = *phase;
                    }
                }
            }
            chunks[best_match..].to_vec()
        } else {
            // Baseline has either scrolled completely off-screen or been replaced by new speech.
            self.baseline.clear();
            chunks.to_vec()
        }
    }
}

/// Finds the best alignment `(start_h, overlap)` between a suffix of `history` and a prefix of
/// `incoming`.
fn align_chunks(
    history: &[TrackedSentence],
    incoming: &[(String, Phase)],
    allow_unanchored_rewrite: bool,
) -> Option<(usize, usize)> {
    let n = history.len();
    let m = incoming.len();
    if n == 0 || m == 0 {
        return None;
    }

    let mut best: Option<(usize, usize, usize)> = None; // (overlap, score, start_h)

    for start_h in 0..n {
        let overlap = (n - start_h).min(m);
        let mut score = 0usize;
        let mut matched_all = true;

        for (i, (inc_text, inc_phase)) in incoming.iter().take(overlap).enumerate() {
            let h = &history[start_h + i];
            let is_last_history = start_h + i == n - 1;

            if h.match_text == *inc_text {
                score += 3;
            } else if is_same_sentence(&h.match_text, inc_text) {
                score += 2;
            } else if is_last_history
                && h.emitted_phase == Phase::Open
                && i > 0
                && *inc_phase == Phase::Open
            {
                // Anchored by at least one preceding matching sentence: allow full ASR rewrite
                // of the currently open trailing sentence.
                score += 1;
            } else if is_last_history
                && n == 1
                && allow_unanchored_rewrite
                && h.emitted_phase == Phase::Open
                && m == 1
                && *inc_phase == Phase::Open
            {
                // Single open sentence rewritten in-place by ASR without an intervening empty gap.
                score += 1;
            } else {
                matched_all = false;
                break;
            }
        }

        if matched_all {
            let candidate = (overlap, score, start_h);
            if best.is_none_or(|cur| candidate > cur) {
                best = Some(candidate);
            }
        }
    }

    best.map(|(overlap, _score, start_h)| (start_h, overlap))
}

/// Splits preprocessed text into normalized `(text, Phase)` chunks, enforcing the 400-char S5
/// limit on every chunk.
pub(crate) fn split_into_chunks(preprocessed: &str) -> Vec<(String, Phase)> {
    if preprocessed.is_empty() {
        return Vec::new();
    }

    let chars: Vec<(usize, char)> = preprocessed.char_indices().collect();
    let mut raw_sentences: Vec<(String, Phase)> = Vec::new();
    let mut start_byte = 0usize;

    for (idx, &(byte_pos, ch)) in chars.iter().enumerate() {
        if !is_sentence_terminator(ch) {
            continue;
        }
        // Do not split on decimal points such as `3.14`.
        if ch == '.' {
            let prev_digit = idx > 0 && chars[idx - 1].1.is_ascii_digit();
            let next_digit = idx + 1 < chars.len() && chars[idx + 1].1.is_ascii_digit();
            if prev_digit && next_digit {
                continue;
            }
        }

        let end_byte = byte_pos + ch.len_utf8();
        let slice = collapse_whitespace(&preprocessed[start_byte..end_byte]);
        if !slice.is_empty() {
            raw_sentences.push((slice, Phase::Closed));
        }
        start_byte = end_byte;
    }

    if start_byte < preprocessed.len() {
        let tail = collapse_whitespace(&preprocessed[start_byte..]);
        if !tail.is_empty() {
            raw_sentences.push((tail, Phase::Open));
        }
    }

    let mut chunks = Vec::with_capacity(raw_sentences.len());
    for (sentence, phase) in raw_sentences {
        enforce_max_chars(&sentence, phase, &mut chunks);
    }
    chunks
}

/// Splits a sentence exceeding [`MAX_SENTENCE_CHARS`] into deterministic `<= 400`-char slices.
/// All slices before the final slice are force-closed (S5).
fn enforce_max_chars(sentence: &str, final_phase: Phase, out: &mut Vec<(String, Phase)>) {
    let mut remaining = sentence.trim();
    while !remaining.is_empty() {
        let char_count = remaining.chars().count();
        if char_count <= MAX_SENTENCE_CHARS {
            out.push((remaining.to_string(), final_phase));
            break;
        }

        // Find the byte offset of the 400th character.
        let hard_cut = remaining
            .char_indices()
            .nth(MAX_SENTENCE_CHARS)
            .map_or(remaining.len(), |(idx, _)| idx);

        // Prefer splitting on the last whitespace at or before `hard_cut` so words stay intact
        // and the split boundary stays stable as more text is appended on the right.
        let split_at = remaining[..hard_cut]
            .rfind(char::is_whitespace)
            .filter(|&pos| pos > 0)
            .unwrap_or(hard_cut);

        let piece = collapse_whitespace(&remaining[..split_at]);
        if !piece.is_empty() {
            out.push((piece, Phase::Closed));
        }
        remaining = remaining[split_at..].trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{CaptionEvent, SourceStatus};

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    /// Verifies invariants S1–S7 on a full `CaptionEvent` stream.
    fn assert_invariants(events: &[CaptionEvent], baseline_texts: &[&str]) {
        let mut ready_seen = false;
        let mut max_id = 0u64;
        let mut last_for_id = std::collections::HashMap::<u64, (String, Phase)>::new();

        for (idx, ev) in events.iter().enumerate() {
            match ev {
                CaptionEvent::Status(SourceStatus::Ready) => {
                    ready_seen = true;
                }
                CaptionEvent::Status(_) => {}
                CaptionEvent::Sentence(u) => {
                    assert!(
                        ready_seen,
                        "S6 violated at event {idx}: Sentence before Ready"
                    );
                    assert!(u.id.0 >= 1, "S1 violated: id must start at 1");

                    // S5 checks.
                    assert!(!u.text.is_empty(), "S5 violated: empty text at event {idx}");
                    assert_eq!(
                        u.text,
                        u.text.trim(),
                        "S5 violated: untrimmed text at event {idx}"
                    );
                    assert!(
                        !u.text.contains("  ")
                            && !u.text.contains('\n')
                            && !u.text.contains('\r')
                            && !u.text.contains('\t'),
                        "S5 violated: unnormalized whitespace at event {idx}: {:?}",
                        u.text
                    );
                    assert!(
                        u.text.chars().count() <= MAX_SENTENCE_CHARS,
                        "S5 violated: length {} > 400 at event {idx}",
                        u.text.chars().count()
                    );

                    // S7 check.
                    for &base in baseline_texts {
                        assert_ne!(
                            u.text, base,
                            "S7 violated at event {idx}: emitted baseline text {base:?}"
                        );
                    }

                    if !last_for_id.contains_key(&u.id.0) {
                        assert_eq!(
                            u.id.0,
                            max_id + 1,
                            "S1 violated at event {idx}: expected id {}, got {}",
                            max_id + 1,
                            u.id.0
                        );
                        max_id = u.id.0;
                    } else {
                        assert!(
                            u.id.0 >= max_id.saturating_sub(1),
                            "S3 violated at event {idx}: updated id {} when max_id={}",
                            u.id.0,
                            max_id
                        );
                        if let Some((prev_text, prev_phase)) = last_for_id.get(&u.id.0) {
                            assert!(
                                prev_text != &u.text || prev_phase != &u.phase,
                                "S2 violated at event {idx}: duplicate (text, phase) for id {}",
                                u.id.0
                            );
                        }
                    }

                    last_for_id.insert(u.id.0, (u.text.clone(), u.phase));
                }
            }
        }
    }

    #[test]
    fn sentence_grows_closes_reverts_on_pause_period_and_recloses() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (100, "I"),
            (150, "I think"),
            (200, "I think."),
            (250, "I think we should go"),
            (300, "I think we should go."),
        ];

        for (t, raw) in snapshots {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let updates: Vec<&SentenceUpdate> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some(u),
                _ => None,
            })
            .collect();

        assert_eq!(updates.len(), 5);
        assert!(updates.iter().all(|u| u.id == SentenceId(1)));
        assert_eq!(updates[2].phase, Phase::Closed);
        assert_eq!(updates[3].phase, Phase::Open);
        assert_eq!(updates[4].phase, Phase::Closed);
        assert_eq!(updates[4].text, "I think we should go.");
    }

    #[test]
    fn closed_sentence_revision_within_s3_and_frozen_beyond_s3() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        for (t, raw) in [
            (100, "First cat. Second dog. Third bird"),
            // Revise id=1 (frozen: 1 < 3 - 1) and id=2 (mutable: 2 >= 3 - 1) simultaneously.
            (200, "First hat. Second fog. Third bird flies."),
        ] {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let second_tick: Vec<&SentenceUpdate> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) if u.at == ts(200) => Some(u),
                _ => None,
            })
            .collect();

        assert_eq!(second_tick.len(), 2);
        assert_eq!(second_tick[0].id, SentenceId(2));
        assert_eq!(second_tick[0].text, "Second fog.");
        assert_eq!(second_tick[1].id, SentenceId(3));
        assert_eq!(second_tick[1].text, "Third bird flies.");
    }

    #[test]
    fn startup_baseline_suppressed_and_rolling_scroll_handled() {
        let mut seg = Segmenter::with_initial_snapshot("Old sentence one. Old sentence two.");
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (0, "Old sentence one. Old sentence two."),
            (100, "Old sentence one. Old sentence two. Fresh start"),
            (200, "Old sentence two. Fresh start."),
            (300, "Fresh start. Second new sentence."),
            (400, "Second new sentence. Third new sentence."),
        ];

        for (t, raw) in snapshots {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &["Old sentence one.", "Old sentence two."]);
        let texts: Vec<(u64, &str, Phase)> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some((u.id.0, u.text.as_str(), u.phase)),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                (1, "Fresh start", Phase::Open),
                (1, "Fresh start.", Phase::Closed),
                (2, "Second new sentence.", Phase::Closed),
                (3, "Third new sentence.", Phase::Closed),
            ]
        );
    }

    #[test]
    fn over_400_chars_force_closes_and_continues_stably() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let base_words = (0..65)
            .map(|i| format!("word{i:02}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(base_words.chars().count() > MAX_SENTENCE_CHARS);

        let partial_350: String = base_words.chars().take(350).collect();
        let extended = format!("{base_words} finalword.");

        for (t, raw) in [
            (100, partial_350.as_str()),
            (200, base_words.as_str()),
            (300, extended.as_str()),
        ] {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let updates: Vec<&SentenceUpdate> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some(u),
                _ => None,
            })
            .collect();
        assert!(updates
            .iter()
            .any(|u| u.id == SentenceId(1) && u.phase == Phase::Closed));
        assert!(updates
            .iter()
            .any(|u| u.id == SentenceId(2) && u.phase == Phase::Closed));
    }

    #[test]
    fn reconnect_preserves_monotonic_ids() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        for u in seg.push_snapshot("Before crash.", ts(100)) {
            stream.push(CaptionEvent::Sentence(u));
        }
        stream.push(CaptionEvent::Status(SourceStatus::Lost {
            reason: "closed".to_string(),
        }));
        seg.reset_for_reconnect("Ready to caption in English (United States)");
        stream.push(CaptionEvent::Status(SourceStatus::Ready));

        for u in seg.push_snapshot("Ready to caption in English (United States)", ts(200)) {
            stream.push(CaptionEvent::Sentence(u));
        }
        for u in seg.push_snapshot("After recovery.", ts(300)) {
            stream.push(CaptionEvent::Sentence(u));
        }

        assert_invariants(&stream, &["Ready to caption in English (United States)"]);
        let ids: Vec<u64> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some(u.id.0),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec![1, 2]);
    }
}

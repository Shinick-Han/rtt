//! Pure snapshot-to-`SentenceUpdate` state machine enforcing invariants S1–S7.

use rtt_core::{Phase, SentenceId, SentenceUpdate, Timestamp};

use crate::preprocess::{
    collapse_whitespace, is_idle_guidance_text, is_same_sentence, is_sentence_terminator,
    preprocess_caption,
};

/// Maximum character count allowed in a single [`SentenceUpdate::text`] (invariant S5).
pub const MAX_SENTENCE_CHARS: usize = 400;

/// Default settle delay in milliseconds before promoting the trailing punctuated sentence
/// in the Live Captions window from [`Phase::Open`] to [`Phase::Closed`].
pub const CLOSE_SETTLE_MS: u64 = 400;

/// Maximum number of recent tracked sentences retained for rolling-window alignment.
const MAX_TRACKED_HISTORY: usize = 128;

/// Maximum consecutive skipped slots allowed between two matched anchors inside the window.
const MAX_INTERIOR_GAP: usize = 4;

/// Score penalty per skipped slot (in either `history` or `incoming`) between two anchors.
const INTERIOR_GAP_PENALTY: i32 = 75;

/// Small bonus for contiguous diagonal transitions (no interior skip).
const CONTIGUOUS_BONUS: i32 = 5;

#[derive(Debug, Clone)]
struct TrackedSentence {
    /// Session `SentenceId`, or `None` for a frozen interior mirror slot absorbed from a
    /// mid-window split so subsequent polls align contiguously without emitting events.
    id: Option<SentenceId>,
    /// Last emitted text (used for S2 deduplication).
    emitted_text: String,
    /// Last emitted phase (used for S2 deduplication).
    emitted_phase: Phase,
    /// Latest observed text at this slot (used for alignment on subsequent snapshots).
    match_text: String,
    /// Normalized alphanumeric/lowercase key for fast O(L) punctuation/case-insensitive matching.
    norm_key: String,
}

#[derive(Debug, Clone)]
struct BaselineChunk {
    text: String,
    phase: Phase,
}

#[derive(Debug, Clone)]
struct PendingClose {
    id: SentenceId,
    text: String,
    since: Timestamp,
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
    last_raw: Option<String>,
    last_anchor_start_h: usize,
    saw_empty_gap: bool,
    filter_initial_guidance: bool,
    awaiting_first_after_connect: bool,
    close_settle_ms: u64,
    pending_close: Option<PendingClose>,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Segmenter {
    /// Creates a fresh segmenter with an empty startup baseline and the default trailing close
    /// settle delay ([`CLOSE_SETTLE_MS`]).
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: 1,
            max_emitted_id: 0,
            history: Vec::new(),
            baseline: Vec::new(),
            last_raw: None,
            last_anchor_start_h: 0,
            saw_empty_gap: false,
            filter_initial_guidance: true,
            awaiting_first_after_connect: true,
            close_settle_ms: CLOSE_SETTLE_MS,
            pending_close: None,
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

    /// Overrides the trailing-sentence close settle delay in milliseconds (defaults to
    /// [`CLOSE_SETTLE_MS`]). Setting `0` disables the settle delay.
    #[must_use]
    pub fn with_close_settle_ms(mut self, ms: u64) -> Self {
        self.close_settle_ms = ms;
        if ms == 0 {
            self.pending_close = None;
        }
        self
    }

    /// Returns the configured trailing-sentence close settle delay in milliseconds.
    #[must_use]
    pub const fn close_settle_ms(&self) -> u64 {
        self.close_settle_ms
    }

    /// Seeds the S7 startup baseline from an initial raw caption snapshot.
    pub fn seed_baseline(&mut self, raw: &str) {
        let processed = preprocess_caption(raw);
        self.baseline = split_into_chunks(&processed)
            .into_iter()
            .map(|(text, phase)| BaselineChunk { text, phase })
            .collect();
        self.last_raw = Some(raw.to_string());
        self.saw_empty_gap = false;
        self.pending_close = None;
    }

    /// Resets rolling-window alignment after a `Lost -> Ready` reconnect while preserving
    /// monotonic `SentenceId` numbering (S1) and S3 freeze boundaries.
    pub fn reset_for_reconnect(&mut self, initial_raw: &str) {
        self.history.clear();
        self.last_anchor_start_h = 0;
        self.pending_close = None;
        self.awaiting_first_after_connect = true;
        self.seed_baseline(initial_raw);
    }

    /// Processes a new raw Live Captions snapshot at timestamp `at` and returns any resulting
    /// [`SentenceUpdate`] events in emission order.
    pub fn push_snapshot(&mut self, raw: &str, at: Timestamp) -> Vec<SentenceUpdate> {
        if self.last_raw.as_deref() == Some(raw) {
            return self.check_pending_close_on_unchanged(at);
        }
        self.last_raw = Some(raw.to_string());

        let processed = preprocess_caption(raw);
        if processed.is_empty() {
            self.saw_empty_gap = true;
            self.pending_close = None;
            return Vec::new();
        }

        if self.history.is_empty()
            && self.awaiting_first_after_connect
            && self.filter_initial_guidance
            && is_idle_guidance_text(raw)
        {
            self.seed_baseline(raw);
            return Vec::new();
        }

        let chunks = split_into_chunks(&processed);
        if chunks.is_empty() {
            self.saw_empty_gap = true;
            self.pending_close = None;
            return Vec::new();
        }

        let incoming = self.strip_baseline(&chunks);
        if incoming.is_empty() {
            self.pending_close = None;
            return Vec::new();
        }

        let allow_unanchored_rewrite = !self.saw_empty_gap;
        self.saw_empty_gap = false;

        if self.history.is_empty() {
            let m = incoming.len();
            let mut events = Vec::with_capacity(m);
            for (idx, (text, phase)) in incoming.into_iter().enumerate() {
                let effective = if idx + 1 == m {
                    let next_id = SentenceId(self.next_id);
                    self.resolve_trailing_phase(Some(next_id), false, &text, phase, at)
                } else {
                    phase
                };
                events.push(self.emit_new(text, effective, at));
            }
            return events;
        }

        // Fast path: handle the common steady-state case where all chunks before the trailing
        // chunk match `history` contiguously (no DP, no Levenshtein).
        if let Some(events) = self.try_fast_path(&incoming, at) {
            self.trim_history();
            return events;
        }

        // General path: monotonic local anchor alignment resilient to clipped top fragments,
        // mid-window frozen splits/merges, tail merges/rewrites, and dropped speculative tails.
        let inc_keys: Vec<String> = incoming.iter().map(|(t, _)| normalize_key(t)).collect();
        let anchors = align_with_anchors(&self.history, &incoming, &inc_keys);

        let events = if anchors.is_empty() {
            self.handle_unanchored(incoming, allow_unanchored_rewrite, at)
        } else {
            self.apply_anchors(&anchors, incoming, inc_keys, at)
        };

        self.trim_history();
        events
    }

    /// Checks whether a pending trailing close has matured while the raw snapshot stayed identical.
    fn check_pending_close_on_unchanged(&mut self, at: Timestamp) -> Vec<SentenceUpdate> {
        let Some(ref pending) = self.pending_close else {
            return Vec::new();
        };
        if at.saturating_elapsed_ms(pending.since) < self.close_settle_ms {
            return Vec::new();
        }

        let pending = match self.pending_close.take() {
            Some(p) => p,
            None => return Vec::new(),
        };
        let min_mutable_id = self.max_emitted_id.saturating_sub(1);
        if let Some(slot) = self
            .history
            .iter_mut()
            .rev()
            .find(|s| s.id == Some(pending.id))
        {
            if slot.match_text == pending.text {
                if let Some(ev) =
                    update_slot(slot, &pending.text, Phase::Closed, min_mutable_id, at)
                {
                    return vec![ev];
                }
            }
        }
        Vec::new()
    }

    /// Computes the effective phase for the trailing chunk of `incoming` and updates
    /// `self.pending_close`. Non-trailing chunks always close immediately without calling this.
    fn resolve_trailing_phase(
        &mut self,
        id: Option<SentenceId>,
        already_closed: bool,
        text: &str,
        raw_phase: Phase,
        at: Timestamp,
    ) -> Phase {
        if self.close_settle_ms == 0 || raw_phase == Phase::Open {
            self.pending_close = None;
            return raw_phase;
        }
        let Some(sid) = id else {
            self.pending_close = None;
            return raw_phase;
        };
        if already_closed {
            self.pending_close = None;
            return Phase::Closed;
        }
        if let Some(ref pending) = self.pending_close {
            if pending.id == sid && pending.text == text {
                if at.saturating_elapsed_ms(pending.since) >= self.close_settle_ms {
                    self.pending_close = None;
                    return Phase::Closed;
                }
                return Phase::Open;
            }
        }
        self.pending_close = Some(PendingClose {
            id: sid,
            text: text.to_string(),
            since: at,
        });
        Phase::Open
    }

    /// O(M) fast path for steady-state ticks where `incoming[..m-1]` is an exact contiguous
    /// match in `self.history` ending at `n - 1` (tail update) or `n` (single new sentence).
    fn try_fast_path(
        &mut self,
        incoming: &[(String, Phase)],
        at: Timestamp,
    ) -> Option<Vec<SentenceUpdate>> {
        let m = incoming.len();
        let n = self.history.len();
        if m == 0 || n == 0 {
            return None;
        }

        // Candidate 1: `incoming[..m-1]` matches `history[n - m .. n - 1]`, updating `history[n - 1]`.
        if n >= m {
            let start_h = n - m;
            if prefix_exact_match(&self.history[start_h..n - 1], &incoming[..m - 1]) {
                let (tail_text, tail_phase) = &incoming[m - 1];
                let min_mutable_id = self.max_emitted_id.saturating_sub(1);
                let tail_matches_or_is_mutable_replace = {
                    let h = &self.history[n - 1];
                    h.match_text == *tail_text
                        || is_same_sentence(&h.match_text, tail_text)
                        || (m >= 2 && h.id.is_some_and(|sid| sid.0 >= min_mutable_id))
                };
                if tail_matches_or_is_mutable_replace {
                    self.last_anchor_start_h = start_h;
                    let mut events = Vec::new();
                    // Promote any non-trailing matched slot that was still Open to Closed first.
                    for (slot, (inc_text, inc_phase)) in self.history[start_h..n - 1]
                        .iter_mut()
                        .zip(incoming[..m - 1].iter())
                    {
                        if let Some(ev) =
                            update_slot(slot, inc_text, *inc_phase, min_mutable_id, at)
                        {
                            events.push(ev);
                        }
                    }
                    let tail_id = self.history[n - 1].id;
                    let already_closed = self.history[n - 1].emitted_phase == Phase::Closed;
                    let effective_phase = self.resolve_trailing_phase(
                        tail_id,
                        already_closed,
                        tail_text,
                        *tail_phase,
                        at,
                    );
                    if let Some(ev) = update_slot(
                        &mut self.history[n - 1],
                        tail_text,
                        effective_phase,
                        min_mutable_id,
                        at,
                    ) {
                        events.push(ev);
                    }
                    return Some(events);
                }
            }
        }

        // Candidate 2: `incoming[..m-1]` matches `history[n - (m - 1) .. n]`, appending 1 new sentence.
        if m >= 2 && n >= m - 1 {
            let start_h = n - (m - 1);
            if prefix_exact_match(&self.history[start_h..n], &incoming[..m - 1]) {
                self.last_anchor_start_h = start_h;
                let min_mutable_id = self.max_emitted_id.saturating_sub(1);
                let mut events = Vec::new();
                // Immediately close any preceding slot that was waiting in close-settle BEFORE
                // allocating the new id for the newly started trailing sentence.
                for (slot, (inc_text, inc_phase)) in self.history[start_h..n]
                    .iter_mut()
                    .zip(incoming[..m - 1].iter())
                {
                    if let Some(ev) = update_slot(slot, inc_text, *inc_phase, min_mutable_id, at) {
                        events.push(ev);
                    }
                }
                let (tail_text, tail_phase) = &incoming[m - 1];
                let next_id = SentenceId(self.next_id);
                let effective_phase =
                    self.resolve_trailing_phase(Some(next_id), false, tail_text, *tail_phase, at);
                events.push(self.emit_new(tail_text.clone(), effective_phase, at));
                return Some(events);
            }
        }

        None
    }

    fn handle_unanchored(
        &mut self,
        incoming: Vec<(String, Phase)>,
        allow_unanchored_rewrite: bool,
        at: Timestamp,
    ) -> Vec<SentenceUpdate> {
        if self.history.len() == 1
            && incoming.len() == 1
            && allow_unanchored_rewrite
            && self.history[0].emitted_phase == Phase::Open
            && incoming[0].1 == Phase::Open
        {
            self.pending_close = None;
            let min_mutable_id = self.max_emitted_id.saturating_sub(1);
            if let Some(ev) = update_slot(
                &mut self.history[0],
                &incoming[0].0,
                incoming[0].1,
                min_mutable_id,
                at,
            ) {
                return vec![ev];
            }
            return Vec::new();
        }

        let m = incoming.len();
        let mut events = Vec::with_capacity(m);
        for (idx, (text, phase)) in incoming.into_iter().enumerate() {
            let effective = if idx + 1 == m {
                let next_id = SentenceId(self.next_id);
                self.resolve_trailing_phase(Some(next_id), false, &text, phase, at)
            } else {
                phase
            };
            events.push(self.emit_new(text, effective, at));
        }
        events
    }

    fn apply_anchors(
        &mut self,
        anchors: &[(usize, usize)],
        incoming: Vec<(String, Phase)>,
        inc_keys: Vec<String>,
        at: Timestamp,
    ) -> Vec<SentenceUpdate> {
        let first_h = anchors[0].0;
        let last_h = anchors[anchors.len() - 1].0;
        let last_inc = anchors[anchors.len() - 1].1;
        let total_inc = incoming.len();
        self.last_anchor_start_h = first_h;

        // Compute S3 boundary BEFORE allocating any new ids so updates to `max_emitted_id - 1`
        // are emitted while still inside the latest-two window.
        let min_mutable_id = self.max_emitted_id.saturating_sub(1);
        let mut events = Vec::new();

        // Phase 1: rebuild the aligned span `history[first_h..=last_h]` so anchored slots update
        // in-place, interior split chunks become frozen mirrors (`id: None`), and merged/deleted
        // interior slots are retired cleanly.
        let mut updated_span = Vec::with_capacity(last_inc - anchors[0].1 + 1);
        for (idx, &(ah, ai)) in anchors.iter().enumerate() {
            let mut slot = self.history[ah].clone();
            let (ref inc_text, inc_phase) = incoming[ai];
            let effective_phase = if ai + 1 == total_inc {
                let already_closed = slot.emitted_phase == Phase::Closed;
                self.resolve_trailing_phase(slot.id, already_closed, inc_text, inc_phase, at)
            } else {
                inc_phase
            };
            if let Some(ev) = update_slot(&mut slot, inc_text, effective_phase, min_mutable_id, at)
            {
                events.push(ev);
            }
            updated_span.push(slot);

            if let Some(&(_, next_ai)) = anchors.get(idx + 1) {
                for mid_i in (ai + 1)..next_ai {
                    updated_span.push(TrackedSentence {
                        id: None,
                        emitted_text: String::new(),
                        emitted_phase: incoming[mid_i].1,
                        match_text: incoming[mid_i].0.clone(),
                        norm_key: inc_keys[mid_i].clone(),
                    });
                }
            }
        }

        let span_len = updated_span.len();
        self.history.splice(first_h..=last_h, updated_span);
        let new_last_h = first_h + span_len - 1;

        // Phase 2: reconcile any trailing slots after the last anchor.
        let tail_h_start = new_last_h + 1;
        let rem_h_len = self.history.len().saturating_sub(tail_h_start);
        let rem_inc_start = last_inc + 1;
        let rem_inc_len = total_inc.saturating_sub(rem_inc_start);

        if rem_h_len == 0 && rem_inc_len > 0 {
            for (offset, (text, phase)) in incoming.into_iter().skip(rem_inc_start).enumerate() {
                let is_trailing = rem_inc_start + offset + 1 == total_inc;
                let effective = if is_trailing {
                    let next_id = SentenceId(self.next_id);
                    self.resolve_trailing_phase(Some(next_id), false, &text, phase, at)
                } else {
                    phase
                };
                events.push(self.emit_new(text, effective, at));
            }
        } else if rem_h_len > 0 && rem_inc_len == 0 {
            // Trailing speculative sentences vanished (e.g. Live Captions dropped short tail
            // fragments). Truncate when backed by a multi-sentence anchor or changed tail anchor.
            if (anchors.len() >= 2 && rem_h_len <= 4) || !events.is_empty() {
                self.history.truncate(tail_h_start);
            }
        } else if rem_h_len > 0 && rem_inc_len > 0 {
            let first_rem_inc = &incoming[rem_inc_start];
            let first_rem_key = &inc_keys[rem_inc_start];

            // First check whether `incoming[rem_inc_start]` matches a later slot in `rem_h`
            // (for example, when the previous two sentences merged and an Open tail followed).
            let matched_offset = self.history[tail_h_start..].iter().position(|h| {
                h.match_text == first_rem_inc.0
                    || (!h.norm_key.is_empty() && h.norm_key == *first_rem_key)
                    || is_same_sentence(&h.match_text, &first_rem_inc.0)
            });

            if let Some(offset) = matched_offset {
                // Drop superseded slots between `last_h` and the matched tail slot.
                if offset > 0 {
                    self.history.drain(tail_h_start..tail_h_start + offset);
                }
                let mut h_idx = tail_h_start;
                let mut i_idx = rem_inc_start;
                while h_idx < self.history.len() && i_idx < total_inc {
                    let (ref inc_text, inc_phase) = incoming[i_idx];
                    let (ref h_text, ref h_key) = (
                        self.history[h_idx].match_text.clone(),
                        self.history[h_idx].norm_key.clone(),
                    );
                    let fits = *h_text == *inc_text
                        || (!h_key.is_empty() && *h_key == inc_keys[i_idx])
                        || is_same_sentence(h_text, inc_text)
                        || self.history[h_idx]
                            .id
                            .is_some_and(|sid| sid.0 >= min_mutable_id);
                    if fits {
                        let effective = if i_idx + 1 == total_inc {
                            let slot_id = self.history[h_idx].id;
                            let already_closed = self.history[h_idx].emitted_phase == Phase::Closed;
                            self.resolve_trailing_phase(
                                slot_id,
                                already_closed,
                                inc_text,
                                inc_phase,
                                at,
                            )
                        } else {
                            inc_phase
                        };
                        if let Some(ev) = update_slot(
                            &mut self.history[h_idx],
                            inc_text,
                            effective,
                            min_mutable_id,
                            at,
                        ) {
                            events.push(ev);
                        }
                        h_idx += 1;
                        i_idx += 1;
                    } else {
                        break;
                    }
                }
                if h_idx < self.history.len() {
                    self.history.truncate(h_idx);
                }
                for (offset, (text, phase)) in incoming.into_iter().skip(i_idx).enumerate() {
                    let is_trailing = i_idx + offset + 1 == total_inc;
                    let effective = if is_trailing {
                        let next_id = SentenceId(self.next_id);
                        self.resolve_trailing_phase(Some(next_id), false, &text, phase, at)
                    } else {
                        phase
                    };
                    events.push(self.emit_new(text, effective, at));
                }
            } else {
                // True tail replacement with low edit-distance similarity (e.g. "Not not." ->
                // "Not even."): update `history[tail_h_start]` in-place within S3, drop any
                // superseded extra tail slots, and emit any additional trailing chunks as new ids.
                let first_is_trailing = rem_inc_start + 1 == total_inc;
                let first_effective = if first_is_trailing {
                    let slot_id = self.history[tail_h_start].id;
                    let already_closed = self.history[tail_h_start].emitted_phase == Phase::Closed;
                    self.resolve_trailing_phase(
                        slot_id,
                        already_closed,
                        &first_rem_inc.0,
                        first_rem_inc.1,
                        at,
                    )
                } else {
                    first_rem_inc.1
                };
                if let Some(ev) = update_slot(
                    &mut self.history[tail_h_start],
                    &first_rem_inc.0,
                    first_effective,
                    min_mutable_id,
                    at,
                ) {
                    events.push(ev);
                }
                self.history.truncate(tail_h_start + 1);
                for (offset, (text, phase)) in
                    incoming.into_iter().skip(rem_inc_start + 1).enumerate()
                {
                    let is_trailing = rem_inc_start + 1 + offset + 1 == total_inc;
                    let effective = if is_trailing {
                        let next_id = SentenceId(self.next_id);
                        self.resolve_trailing_phase(Some(next_id), false, &text, phase, at)
                    } else {
                        phase
                    };
                    events.push(self.emit_new(text, effective, at));
                }
            }
        }

        events
    }

    fn emit_new(&mut self, text: String, phase: Phase, at: Timestamp) -> SentenceUpdate {
        self.awaiting_first_after_connect = false;
        let id = SentenceId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.max_emitted_id = self.max_emitted_id.max(id.0);
        let norm_key = normalize_key(&text);
        self.history.push(TrackedSentence {
            id: Some(id),
            emitted_text: text.clone(),
            emitted_phase: phase,
            match_text: text.clone(),
            norm_key,
        });
        SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id,
            text,
            phase,
            at,
        }
    }

    fn trim_history(&mut self) {
        if self.history.len() > MAX_TRACKED_HISTORY {
            let drop_count = self.history.len() - MAX_TRACKED_HISTORY;
            self.history.drain(..drop_count);
            self.last_anchor_start_h = self.last_anchor_start_h.saturating_sub(drop_count);
        }
    }

    /// Strips any leading chunks belonging to the S7 startup baseline (including up to 2 clipped
    /// leading fragments preceding a baseline suffix).
    fn strip_baseline(&mut self, chunks: &[(String, Phase)]) -> Vec<(String, Phase)> {
        if self.baseline.is_empty() {
            return chunks.to_vec();
        }

        let b_len = self.baseline.len();
        let max_skip = 2usize.min(chunks.len());
        let mut best: Option<(usize, usize)> = None; // (suffix_len, consumed_end)

        for skip_c in 0..=max_skip {
            let avail = chunks.len() - skip_c;
            for start_b in 0..b_len {
                let suffix_len = b_len - start_b;
                if suffix_len > avail {
                    continue;
                }
                if skip_c > 0 && b_len >= 2 && suffix_len < 1 {
                    continue;
                }
                let all_match = self.baseline[start_b..]
                    .iter()
                    .enumerate()
                    .zip(chunks[skip_c..].iter())
                    .all(|((offset, b_chunk), (c_text, _))| {
                        if b_chunk.text == *c_text {
                            true
                        } else if start_b + offset == b_len - 1 {
                            is_same_sentence(&b_chunk.text, c_text)
                        } else {
                            normalize_key(&b_chunk.text) == normalize_key(c_text)
                        }
                    });
                if all_match {
                    let consumed_end = skip_c + suffix_len;
                    if best.is_none_or(|(best_len, _)| suffix_len > best_len) {
                        best = Some((suffix_len, consumed_end));
                    }
                    break;
                }
            }
            if best.is_some() && skip_c == 0 {
                break;
            }
        }

        if let Some((_suffix_len, consumed_end)) = best {
            if let Some(last_b) = self.baseline.last_mut() {
                if let Some((text, phase)) = chunks.get(consumed_end - 1) {
                    if last_b.phase == Phase::Open || is_same_sentence(&last_b.text, text) {
                        last_b.text.clone_from(text);
                        last_b.phase = *phase;
                    }
                }
            }
            chunks[consumed_end..].to_vec()
        } else {
            self.baseline.clear();
            chunks.to_vec()
        }
    }
}

fn prefix_exact_match(
    history_slice: &[TrackedSentence],
    incoming_slice: &[(String, Phase)],
) -> bool {
    history_slice.len() == incoming_slice.len()
        && history_slice
            .iter()
            .zip(incoming_slice.iter())
            .all(|(h, (t, _))| h.match_text == *t)
}

fn update_slot(
    slot: &mut TrackedSentence,
    inc_text: &str,
    inc_phase: Phase,
    min_mutable_id: u64,
    at: Timestamp,
) -> Option<SentenceUpdate> {
    if slot.match_text != inc_text {
        slot.match_text = inc_text.to_string();
        slot.norm_key = normalize_key(inc_text);
    }

    let sid = slot.id?;
    if slot.emitted_text == inc_text && slot.emitted_phase == inc_phase {
        return None;
    }
    if sid.0 >= min_mutable_id {
        slot.emitted_text = inc_text.to_string();
        slot.emitted_phase = inc_phase;
        Some(SentenceUpdate {
            speech_window: None,
            detected_lang: None,
            translation: None,
            native_translation: false,
            speaker: None,
            source_speaker: None,
            audio_origin: None,
            id: sid,
            text: inc_text.to_string(),
            phase: inc_phase,
            at,
        })
    } else {
        None
    }
}

/// Computes a punctuation-stripped, ASCII-lowercased comparison key in O(L).
fn normalize_key(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                key.push(lc);
            }
            prev_space = false;
        } else if ch.is_whitespace() && !prev_space {
            key.push(' ');
            prev_space = true;
        }
    }
    if key.ends_with(' ') {
        key.pop();
    }
    key
}

fn fast_pair_score(h: &TrackedSentence, inc_text: &str, inc_key: &str) -> Option<i32> {
    let base = (40 + inc_text.chars().count().min(20) * 3) as i32;
    if h.match_text == inc_text {
        return Some(base);
    }
    if !h.norm_key.is_empty() && h.norm_key == inc_key {
        return Some((base * 90) / 100);
    }
    if !h.norm_key.is_empty()
        && !inc_key.is_empty()
        && (h.norm_key.starts_with(inc_key) || inc_key.starts_with(&h.norm_key))
    {
        return Some((base * 85) / 100);
    }
    None
}

fn fuzzy_pair_score(h: &TrackedSentence, inc_text: &str) -> Option<i32> {
    let base = (40 + inc_text.chars().count().min(20) * 3) as i32;
    if is_same_sentence(&h.match_text, inc_text) {
        Some((base * 70) / 100)
    } else {
        None
    }
}

/// Local monotonic anchor alignment between a recent suffix of `history` and `incoming`.
///
/// Leading skips in `history` (scrolled-off old lines) and leading skips in `incoming` (clipped
/// fragments at the top of the window) incur zero penalty. Interior skips between consecutive
/// anchors are bounded by [`MAX_INTERIOR_GAP`] and penalized by [`INTERIOR_GAP_PENALTY`].
///
/// Uses a fast zero-Levenshtein pass (exact, normalized key, and prefix matches) to locate the
/// active diagonal band before invoking Levenshtein similarity only on nearby candidate cells,
/// keeping worst-case per-poll latency well below 1 ms.
fn align_with_anchors(
    history: &[TrackedSentence],
    incoming: &[(String, Phase)],
    inc_keys: &[String],
) -> Vec<(usize, usize)> {
    let n = history.len();
    let m = incoming.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }

    let h_base = n.saturating_sub(m + 48);
    let h_slice = &history[h_base..];
    let hn = h_slice.len();

    // Pass 1: compute O(1)/O(L) fast matches (exact, normalized key, prefix) and identify the
    // dominant diagonal `diag = hi - ii` if any fast match exists.
    let total = hn * m;
    let mut scores = vec![0i32; total];
    let mut best_diag: Option<isize> = None;
    let mut best_diag_weight = 0i32;
    let mut any_fast = false;

    // Count fast match weight per diagonal using a compact offset array (`diag + m`).
    let mut diag_weights = vec![0i32; hn + m + 1];
    let mut row_fast_matched = vec![false; hn];
    let mut col_fast_matched = vec![false; m];

    for (hi, h_slot) in h_slice.iter().enumerate() {
        for (ii, (inc_text, _)) in incoming.iter().enumerate() {
            if let Some(s) = fast_pair_score(h_slot, inc_text, &inc_keys[ii]) {
                scores[hi * m + ii] = s;
                any_fast = true;
                let diag = hi as isize - ii as isize;
                let d_idx = (diag + m as isize) as usize;
                diag_weights[d_idx] += s;
                if diag_weights[d_idx] > best_diag_weight {
                    best_diag_weight = diag_weights[d_idx];
                    best_diag = Some(diag);
                }
            }
        }
    }

    if let Some(dom_diag) = best_diag {
        for hi in 0..hn {
            for ii in 0..m {
                if scores[hi * m + ii] > 0 {
                    let diag = hi as isize - ii as isize;
                    if (diag - dom_diag).abs() <= MAX_INTERIOR_GAP as isize {
                        row_fast_matched[hi] = true;
                        col_fast_matched[ii] = true;
                    }
                }
            }
        }
    }

    // Pass 2: only invoke Levenshtein (`fuzzy_pair_score`) on unmatched cells near the dominant
    // diagonal (when fast anchors exist) or in the recent tail window (when no fast anchor exists).
    let fuzzy_h_start = if any_fast {
        0
    } else {
        hn.saturating_sub(m + 8)
    };
    for (hi, h_slot) in h_slice.iter().enumerate().skip(fuzzy_h_start) {
        if row_fast_matched[hi] {
            continue;
        }
        for (ii, (inc_text, _)) in incoming.iter().enumerate() {
            if col_fast_matched[ii] {
                continue;
            }
            let idx = hi * m + ii;
            if scores[idx] > 0 {
                continue;
            }
            if let Some(dom_diag) = best_diag {
                let diag = hi as isize - ii as isize;
                if (diag - dom_diag).abs() > (MAX_INTERIOR_GAP as isize + 2) {
                    continue;
                }
            }
            if let Some(s) = fuzzy_pair_score(h_slot, inc_text) {
                scores[idx] = s;
            }
        }
    }

    // Pass 3: monotonic local DP over matched cells.
    let mut dp = vec![0i32; total];
    let mut prev = vec![u32::MAX; total];
    let mut best_score = 0i32;
    let mut best_cell: Option<(usize, usize)> = None;

    for hi in 0..hn {
        for ii in 0..m {
            let idx = hi * m + ii;
            let pair_s = scores[idx];
            if pair_s <= 0 {
                continue;
            }

            let mut cell_score = pair_s;
            let mut cell_prev = u32::MAX;

            let min_ph = hi.saturating_sub(MAX_INTERIOR_GAP + 1);
            let min_pi = ii.saturating_sub(MAX_INTERIOR_GAP + 1);

            for ph in min_ph..hi {
                for pi in min_pi..ii {
                    let prev_idx = ph * m + pi;
                    let prev_s = dp[prev_idx];
                    if prev_s <= 0 {
                        continue;
                    }
                    let skipped = (hi - ph - 1) + (ii - pi - 1);
                    if skipped > MAX_INTERIOR_GAP {
                        continue;
                    }
                    let bonus = if skipped == 0 { CONTIGUOUS_BONUS } else { 0 };
                    let cand = prev_s + pair_s + bonus - (skipped as i32) * INTERIOR_GAP_PENALTY;
                    if cand > cell_score {
                        cell_score = cand;
                        cell_prev = prev_idx as u32;
                    }
                }
            }

            dp[idx] = cell_score;
            prev[idx] = cell_prev;

            // Prefer strictly higher score; on ties prefer more recent `hi`, then smaller `ii`
            // (avoiding unnecessarily discarding earlier incoming chunks as clipped debris).
            if cell_score > best_score
                || (cell_score == best_score
                    && best_cell.is_none_or(|(bh, bi)| hi > bh || (hi == bh && ii < bi)))
            {
                best_score = cell_score;
                best_cell = Some((hi, ii));
            }
        }
    }

    let Some((mut cur_h, mut cur_i)) = best_cell else {
        return Vec::new();
    };

    let mut anchors = Vec::new();
    loop {
        anchors.push((h_base + cur_h, cur_i));
        let p = prev[cur_h * m + cur_i];
        if p == u32::MAX {
            break;
        }
        let p_usize = p as usize;
        cur_h = p_usize / m;
        cur_i = p_usize % m;
    }
    anchors.reverse();
    anchors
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
                CaptionEvent::Status(_) | CaptionEvent::AudioBilled { .. } => {}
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
    fn trailing_close_settle_prevents_short_reopen_and_closes_after_400ms() {
        let mut seg = Segmenter::new();
        assert_eq!(seg.close_settle_ms(), CLOSE_SETTLE_MS);
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (100, "I think"),
            // Brief pause period (250ms < 400ms) -> stays Open, never Closed!
            (200, "I think."),
            (400, "I think."),
            (450, "I think we should go"),
            // Final period -> Open immediately at 500, Closed after 400ms unchanged at 900.
            (500, "I think we should go."),
            (850, "I think we should go."),
            (900, "I think we should go."),
        ];

        for (t, raw) in snapshots {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let updates: Vec<(u64, &str, Phase, i64)> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some((u.id.0, u.text.as_str(), u.phase, u.at.0)),
                _ => None,
            })
            .collect();
        assert_eq!(
            updates,
            vec![
                (1, "I think", Phase::Open, 100),
                (1, "I think.", Phase::Open, 200),
                (1, "I think we should go", Phase::Open, 450),
                (1, "I think we should go.", Phase::Open, 500),
                (1, "I think we should go.", Phase::Closed, 900),
            ]
        );
    }

    #[test]
    fn sentence_reverts_to_open_after_settled_close_s4() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (100, "I think."),
            (500, "I think."),             // >= 400ms -> Closed
            (600, "I think we should go"), // S4 reopen -> Open
            (700, "I think we should go."),
            (1100, "I think we should go."), // >= 400ms -> Closed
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
        assert_eq!(updates[0].phase, Phase::Open);
        assert_eq!(updates[1].phase, Phase::Closed);
        assert_eq!(updates[2].phase, Phase::Open);
        assert_eq!(updates[3].phase, Phase::Open);
        assert_eq!(updates[4].phase, Phase::Closed);
    }

    #[test]
    fn trailing_closes_immediately_when_next_sentence_starts_during_settle() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (100, "First done."),
            // Only 50ms later, second sentence starts -> first must close IMMEDIATELY!
            (150, "First done. Second begins"),
        ];

        for (t, raw) in snapshots {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let updates: Vec<(u64, &str, Phase, i64)> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) => Some((u.id.0, u.text.as_str(), u.phase, u.at.0)),
                _ => None,
            })
            .collect();
        assert_eq!(
            updates,
            vec![
                (1, "First done.", Phase::Open, 100),
                (1, "First done.", Phase::Closed, 150),
                (2, "Second begins", Phase::Open, 150),
            ]
        );
    }

    #[test]
    fn closed_sentence_revision_within_s3_and_frozen_beyond_s3() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        for (t, raw) in [
            (100, "First cat. Second dog. Third bird"),
            // Revise id=1 (frozen: 1 < 3 - 1) and id=2 (mutable: 2 >= 3 - 1) simultaneously.
            (200, "First hat. Second fog. Third bird flies."),
            (600, "First hat. Second fog. Third bird flies."),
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
        assert_eq!(second_tick[0].phase, Phase::Closed);
        assert_eq!(second_tick[1].id, SentenceId(3));
        assert_eq!(second_tick[1].text, "Third bird flies.");
        assert_eq!(second_tick[1].phase, Phase::Open);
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
            (800, "Second new sentence. Third new sentence."),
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
                (1, "Fresh start.", Phase::Open),
                (1, "Fresh start.", Phase::Closed),
                (2, "Second new sentence.", Phase::Open),
                (2, "Second new sentence.", Phase::Closed),
                (3, "Third new sentence.", Phase::Open),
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
            (700, extended.as_str()),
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

    #[test]
    fn clipped_leading_fragment_and_repeated_short_utterance_handled_cleanly() {
        let mut seg = Segmenter::new();
        let mut stream = vec![CaptionEvent::Status(SourceStatus::Ready)];

        let snapshots = [
            (100, "First full sentence. Yeah. Third full sentence."),
            (200, "It's. Yeah. Third full sentence. Yeah."),
        ];
        for (t, raw) in snapshots {
            for u in seg.push_snapshot(raw, ts(t)) {
                stream.push(CaptionEvent::Sentence(u));
            }
        }

        assert_invariants(&stream, &[]);
        let second_tick: Vec<(u64, &str, Phase)> = stream
            .iter()
            .filter_map(|e| match e {
                CaptionEvent::Sentence(u) if u.at == ts(200) => {
                    Some((u.id.0, u.text.as_str(), u.phase))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            second_tick,
            vec![
                (3, "Third full sentence.", Phase::Closed),
                (4, "Yeah.", Phase::Open),
            ]
        );
    }
}

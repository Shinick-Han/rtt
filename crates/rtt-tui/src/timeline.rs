//! Pure bottom Live timeline bar scale, gap compression, and label formatting
//! (`timeline-plan` section 3, T-2..T-6).
//!
//! All time-to-cell and cell-to-time mapping lives in this module with zero terminal or state
//! dependencies so it can be unit-tested exhaustively and cached across frames without
//! per-frame heap allocations.

use rtt_core::{KeynoteKind, Timestamp};
use time::{OffsetDateTime, UtcOffset};

/// Empty intervals strictly longer than 10 minutes are compressed into a single `┊` cell (T-3).
pub const GAP_THRESHOLD_MS: i64 = 10 * 60 * 1_000;

/// Maximum number of annotation entries displayed in the timeline hover/click popover (H-3).
pub const TIMELINE_POPOVER_MAX_ITEMS: usize = 5;

/// Marker symbol rendered on a timeline cell containing a pinned key point or memo (H-2).
pub const TIMELINE_MARKER_PINNED_SYMBOL: &str = "•";

/// Marker symbol rendered on a timeline cell containing only automatic key point(s) (H-2).
pub const TIMELINE_MARKER_AUTO_SYMBOL: &str = "·";

/// Marker severity for a single column on the timeline track (`annot-plan` H-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerKind {
    /// Column contains only automatic key point(s) (`·`).
    Auto,
    /// Column contains at least one pinned key point or personal memo (`•`).
    PinnedOrMemo,
}

impl MarkerKind {
    /// Returns the single-cell symbol for this marker (`•` or `·`).
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Auto => TIMELINE_MARKER_AUTO_SYMBOL,
            Self::PinnedOrMemo => TIMELINE_MARKER_PINNED_SYMBOL,
        }
    }
}

/// Flattened annotation item projected onto the bottom Live timeline bar (`annot-plan` H-1..H-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineAnnotation {
    /// Anchor UTC timestamp of this key point or memo.
    pub at: Timestamp,
    /// Origin kind (`Auto`, `Pinned`, or `Memo`).
    pub kind: KeynoteKind,
    /// Single-line display text.
    pub text: String,
    /// Mapped zero-based track column (`0..track_width`).
    pub col: usize,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A contiguous active time span mapped to a horizontal run of cells on the timeline track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineSegment {
    /// Earliest caption timestamp in this active segment.
    pub start: Timestamp,
    /// Latest caption timestamp in this active segment.
    pub end: Timestamp,
    /// Zero-based starting cell index inside the timeline track (`0..track_width`).
    pub start_col: usize,
    /// Number of cells allocated to this segment (`>= 1`).
    pub width: usize,
}

impl TimelineSegment {
    /// Exclusive ending column index (`start_col + width`).
    #[must_use]
    pub const fn end_col(self) -> usize {
        self.start_col + self.width
    }
}

/// Precomputed horizontal timeline mapping for a fixed track width and timestamp sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineScale {
    track_width: usize,
    segments: Vec<TimelineSegment>,
    gap_cols: Vec<usize>,
}

impl TimelineScale {
    /// Builds a compressed timeline scale from chronologically ordered caption `timestamps`
    /// covering `track_width` track cells (T-2, T-3).
    ///
    /// Returns `None` when `timestamps` is empty or `track_width == 0`.
    #[must_use]
    pub fn build(timestamps: &[Timestamp], track_width: usize) -> Option<Self> {
        if timestamps.is_empty() || track_width == 0 {
            return None;
        }

        let mut spans: Vec<(i64, i64)> = Vec::new();
        let first_ms = timestamps[0].as_millis();
        let mut cur_start = first_ms;
        let mut cur_end = first_ms;

        for &ts in &timestamps[1..] {
            let ms = ts.as_millis().max(cur_end);
            if ms.saturating_sub(cur_end) > GAP_THRESHOLD_MS {
                spans.push((cur_start, cur_end));
                cur_start = ms;
                cur_end = ms;
            } else {
                cur_end = ms;
            }
        }
        spans.push((cur_start, cur_end));

        // Each segment needs >= 1 cell and each gap takes 1 `┊` cell, so k segments need 2k - 1
        // cells minimum. If the track is narrower, coalesce the smallest gaps first so major gaps
        // (such as overnight pauses) survive.
        while spans.len() > 1 && spans.len().saturating_mul(2).saturating_sub(1) > track_width {
            let mut smallest_idx = 0usize;
            let mut smallest_gap = i64::MAX;
            for idx in 0..(spans.len() - 1) {
                let gap = spans[idx + 1].0.saturating_sub(spans[idx].1);
                if gap < smallest_gap {
                    smallest_gap = gap;
                    smallest_idx = idx;
                }
            }
            let merged_end = spans[smallest_idx + 1].1;
            spans[smallest_idx].1 = merged_end;
            spans.remove(smallest_idx + 1);
        }

        let seg_count = spans.len();
        let gap_count = seg_count.saturating_sub(1);
        let active_cells = track_width.saturating_sub(gap_count);
        let widths = apportion_widths(&spans, active_cells);

        let mut segments = Vec::with_capacity(seg_count);
        let mut gap_cols = Vec::with_capacity(gap_count);
        let mut cursor = 0usize;
        for (idx, (&(start_ms, end_ms), &width)) in spans.iter().zip(&widths).enumerate() {
            segments.push(TimelineSegment {
                start: Timestamp::from_millis(start_ms),
                end: Timestamp::from_millis(end_ms),
                start_col: cursor,
                width,
            });
            cursor = cursor.saturating_add(width);
            if idx + 1 < seg_count {
                gap_cols.push(cursor);
                cursor = cursor.saturating_add(1);
            }
        }
        debug_assert_eq!(cursor, track_width);

        Some(Self {
            track_width,
            segments,
            gap_cols,
        })
    }

    /// Returns the total number of cells in the track.
    #[must_use]
    pub const fn track_width(&self) -> usize {
        self.track_width
    }

    /// Returns the earliest timestamp covered by this timeline.
    #[must_use]
    pub fn first_time(&self) -> Timestamp {
        self.segments[0].start
    }

    /// Returns the latest timestamp covered by this timeline.
    #[must_use]
    pub fn last_time(&self) -> Timestamp {
        self.segments[self.segments.len() - 1].end
    }

    /// Returns all active segments in chronological left-to-right order.
    #[must_use]
    pub fn segments(&self) -> &[TimelineSegment] {
        &self.segments
    }

    /// Returns zero-based column indices where compressed gap glyphs (`┊`) are rendered.
    #[must_use]
    pub fn gap_cols(&self) -> &[usize] {
        &self.gap_cols
    }

    /// Returns `true` if `col` is a compressed gap cell (`┊`).
    #[must_use]
    pub fn is_gap_col(&self, col: usize) -> bool {
        self.gap_cols.binary_search(&col).is_ok()
    }

    /// Maps a zero-based track column `col` to its corresponding [`Timestamp`] (T-3).
    ///
    /// Out-of-bounds columns clamp to `track_width - 1`.
    #[must_use]
    pub fn cell_to_time(&self, col: usize) -> Timestamp {
        let clamped = col.min(self.track_width.saturating_sub(1));
        if let Ok(gap_idx) = self.gap_cols.binary_search(&clamped) {
            let a = self.segments[gap_idx].end.as_millis();
            let b = self.segments[gap_idx + 1].start.as_millis();
            return Timestamp::from_millis(a + (b - a) / 2);
        }
        let seg = self.segment_containing_col(clamped);
        let t0 = seg.start.as_millis();
        let t1 = seg.end.as_millis();
        if seg.width <= 1 || t1 <= t0 {
            return Timestamp::from_millis(t0 + (t1 - t0) / 2);
        }
        let rel = (clamped - seg.start_col) as u128;
        let denom = (seg.width - 1) as u128;
        let span = (t1 - t0) as u128;
        let offset = (rel * span + denom / 2) / denom;
        Timestamp::from_millis(t0 + offset as i64)
    }

    /// Maps an inclusive pair of track columns `(col_a, col_b)` (in either drag direction) to an
    /// ordered `(from, to)` timestamp range (`from <= to`).
    #[must_use]
    pub fn cell_range_to_time_range(&self, col_a: usize, col_b: usize) -> (Timestamp, Timestamp) {
        let max_col = self.track_width.saturating_sub(1);
        let lo = col_a.min(col_b).min(max_col);
        let hi = col_a.max(col_b).min(max_col);

        let from = if let Ok(gap_idx) = self.gap_cols.binary_search(&lo) {
            self.segments[gap_idx].end
        } else {
            let seg = self.segment_containing_col(lo);
            if seg.width <= 1 {
                seg.start
            } else {
                self.cell_to_time(lo)
            }
        };

        let to = if let Ok(gap_idx) = self.gap_cols.binary_search(&hi) {
            self.segments[gap_idx + 1].start
        } else {
            let seg = self.segment_containing_col(hi);
            if seg.width <= 1 {
                seg.end
            } else {
                self.cell_to_time(hi)
            }
        };

        if from <= to {
            (from, to)
        } else {
            (to, from)
        }
    }

    /// Maps a [`Timestamp`] to its zero-based track column in `0..track_width` (T-3).
    ///
    /// Timestamps before `first_time()` clamp to `0`; timestamps after `last_time()` clamp to
    /// `track_width - 1`; timestamps strictly inside a compressed gap map to that gap's `┊` cell.
    #[must_use]
    pub fn time_to_cell(&self, ts: Timestamp) -> usize {
        let ms = ts.as_millis();
        if ms <= self.first_time().as_millis() {
            return 0;
        }
        if ms >= self.last_time().as_millis() {
            return self.track_width.saturating_sub(1);
        }

        for (idx, seg) in self.segments.iter().enumerate() {
            let t0 = seg.start.as_millis();
            let t1 = seg.end.as_millis();
            if ms <= t1 {
                if seg.width <= 1 || t1 <= t0 {
                    return seg.start_col;
                }
                let elapsed = (ms.saturating_sub(t0)) as u128;
                let span = (t1 - t0) as u128;
                let max_rel = (seg.width - 1) as u128;
                let rel = ((elapsed * max_rel + span / 2) / span) as usize;
                return seg.start_col + rel.min(seg.width - 1);
            }
            if idx + 1 < self.segments.len() && ms < self.segments[idx + 1].start.as_millis() {
                return self.gap_cols[idx];
            }
        }

        self.track_width.saturating_sub(1)
    }

    fn segment_containing_col(&self, col: usize) -> TimelineSegment {
        for seg in &self.segments {
            if col >= seg.start_col && col < seg.end_col() {
                return *seg;
            }
        }
        self.segments[self.segments.len() - 1]
    }
}

fn apportion_widths(spans: &[(i64, i64)], active_cells: usize) -> Vec<usize> {
    let k = spans.len();
    let mut widths = vec![1usize; k];
    let extra = active_cells.saturating_sub(k);
    if extra == 0 {
        return widths;
    }

    let durs: Vec<u128> = spans
        .iter()
        .map(|&(s, e)| {
            let d = e.saturating_sub(s);
            if d > 0 {
                d as u128
            } else {
                0
            }
        })
        .collect();
    let total_dur: u128 = durs.iter().copied().sum();

    if total_dur == 0 {
        let base = extra / k;
        let rem = extra % k;
        for (idx, w) in widths.iter_mut().enumerate() {
            *w += base + usize::from(idx < rem);
        }
        return widths;
    }

    let extra_u128 = extra as u128;
    let mut assigned = 0usize;
    let mut remainders: Vec<(usize, u128, u128)> = Vec::with_capacity(k);
    for (idx, &dur) in durs.iter().enumerate() {
        let num = extra_u128 * dur;
        let q = (num / total_dur) as usize;
        let r = num % total_dur;
        widths[idx] += q;
        assigned += q;
        remainders.push((idx, r, dur));
    }

    let mut leftover = extra.saturating_sub(assigned);
    remainders.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then(b.0.cmp(&a.0))
    });
    for &(idx, _, _) in remainders.iter().take(leftover) {
        widths[idx] += 1;
        leftover = leftover.saturating_sub(1);
        if leftover == 0 {
            break;
        }
    }

    debug_assert_eq!(widths.iter().sum::<usize>(), active_cells);
    widths
}

fn local_parts(ts: Timestamp, offset: UtcOffset) -> Option<(i32, u8, u8, u8, u8)> {
    let dt = OffsetDateTime::from_unix_timestamp(ts.as_millis().div_euclid(1_000))
        .ok()?
        .to_offset(offset);
    Some((
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
    ))
}

fn format_month_day(month: u8, day: u8) -> String {
    let m = MONTHS
        .get(usize::from(month).saturating_sub(1))
        .copied()
        .unwrap_or("???");
    format!("{m} {day}")
}

/// Formats the left-end start label for the timeline bar (T-4):
/// `HH:MM` when `first` is on the same local date as `latest`, or `Mon DD` otherwise.
#[must_use]
pub fn format_timeline_start(first: Timestamp, latest: Timestamp, offset: UtcOffset) -> String {
    let (Some((fy, fm, fd, fh, fmin)), Some((ly, lm, ld, _, _))) =
        (local_parts(first, offset), local_parts(latest, offset))
    else {
        return "--:--".to_string();
    };
    if (fy, fm, fd) == (ly, lm, ld) {
        format!("{fh:02}:{fmin:02}")
    } else {
        format_month_day(fm, fd)
    }
}

/// Formats a selected timeline range for the right-hand inline hint (T-6):
/// - Same day as `latest`: `14:02–14:35`
/// - Same earlier day: `Nov 28 14:02–14:35`
/// - Multi-day range: `Nov 28 23:50–Nov 29 00:15`
#[must_use]
pub fn format_timeline_range(
    from: Timestamp,
    to: Timestamp,
    latest: Timestamp,
    offset: UtcOffset,
) -> String {
    let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
    let (Some((ay, am, ad, ah, amin)), Some((by, bm, bd, bh, bmin)), Some((ly, lm, ld, _, _))) = (
        local_parts(lo, offset),
        local_parts(hi, offset),
        local_parts(latest, offset),
    ) else {
        return "--:--–--:--".to_string();
    };

    let same_day = (ay, am, ad) == (by, bm, bd);
    if same_day && (ay, am, ad) == (ly, lm, ld) {
        format!("{ah:02}:{amin:02}–{bh:02}:{bmin:02}")
    } else if same_day {
        format!(
            "{} {ah:02}:{amin:02}–{bh:02}:{bmin:02}",
            format_month_day(am, ad)
        )
    } else {
        format!(
            "{} {ah:02}:{amin:02}–{} {bh:02}:{bmin:02}",
            format_month_day(am, ad),
            format_month_day(bm, bd)
        )
    }
}

/// Formats a single annotation line for the timeline hover/click popover (`annot-plan` H-3):
/// - `Pinned`: `14:36 ★ text`
/// - `Memo`: `14:36 Memo text`
/// - `Auto`: `14:36 text`
#[must_use]
pub fn format_timeline_annotation(
    at: Timestamp,
    kind: KeynoteKind,
    text: &str,
    offset: UtcOffset,
) -> String {
    let hm = match local_parts(at, offset) {
        Some((_, _, _, h, m)) => format!("{h:02}:{m:02}"),
        None => "--:--".to_string(),
    };
    match kind {
        KeynoteKind::Pinned => format!("{hm} ★ {text}"),
        KeynoteKind::Memo => format!("{hm} Memo {text}"),
        KeynoteKind::Auto => format!("{hm} {text}"),
    }
}

/// Computes per-column [`MarkerKind`] buckets for `annotations` across `track_width` cells (H-2).
///
/// Clears and refills `out` in place so repeated updates reuse capacity.
pub fn fill_timeline_markers(
    annotations: &[TimelineAnnotation],
    track_width: usize,
    out: &mut Vec<Option<MarkerKind>>,
) {
    out.clear();
    out.resize(track_width, None);
    for item in annotations {
        if item.col >= track_width {
            continue;
        }
        let next = match item.kind {
            KeynoteKind::Pinned | KeynoteKind::Memo => MarkerKind::PinnedOrMemo,
            KeynoteKind::Auto => MarkerKind::Auto,
        };
        out[item.col] = match out[item.col] {
            Some(MarkerKind::PinnedOrMemo) => Some(MarkerKind::PinnedOrMemo),
            _ => Some(next),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts_min(base_ms: i64, minutes: i64) -> Timestamp {
        Timestamp::from_millis(base_ms + minutes * 60_000)
    }

    #[test]
    fn empty_or_zero_width_returns_none() {
        let base = 1_795_700_000_000i64;
        assert!(TimelineScale::build(&[], 40).is_none());
        assert!(TimelineScale::build(&[ts_min(base, 0)], 0).is_none());
    }

    #[test]
    fn single_segment_linear_mapping_and_cell_time_roundtrip() {
        let base = 1_795_700_000_000i64;
        // 60 minutes continuous (every 5 min -> no gap > 10 min).
        let times: Vec<Timestamp> = (0..=12).map(|i| ts_min(base, i * 5)).collect();
        let scale = TimelineScale::build(&times, 61).expect("scale");

        assert_eq!(scale.segments().len(), 1);
        assert!(scale.gap_cols().is_empty());
        assert_eq!(scale.first_time(), times[0]);
        assert_eq!(scale.last_time(), *times.last().unwrap());

        // Exact endpoints and midpoint.
        assert_eq!(scale.cell_to_time(0), times[0]);
        assert_eq!(scale.cell_to_time(60), *times.last().unwrap());
        assert_eq!(scale.cell_to_time(30), ts_min(base, 30));
        assert_eq!(scale.time_to_cell(ts_min(base, 30)), 30);

        // Exact cell -> time -> cell roundtrip for every column in the track.
        for col in 0..scale.track_width() {
            let t = scale.cell_to_time(col);
            assert_eq!(scale.time_to_cell(t), col, "roundtrip failed at col={col}");
        }

        // Clamping outside range.
        assert_eq!(scale.time_to_cell(ts_min(base, -10)), 0);
        assert_eq!(scale.time_to_cell(ts_min(base, 120)), 60);
    }

    #[test]
    fn gap_threshold_is_strictly_greater_than_10_minutes() {
        let base = 1_795_700_000_000i64;

        // Exactly 10 minutes (600,000 ms) is NOT compressed.
        let exact_10 = [
            Timestamp::from_millis(base),
            Timestamp::from_millis(base + GAP_THRESHOLD_MS),
        ];
        let s1 = TimelineScale::build(&exact_10, 40).expect("scale");
        assert_eq!(s1.segments().len(), 1);
        assert!(s1.gap_cols().is_empty());

        // 10 minutes + 1 ms IS compressed into 1 gap cell.
        let over_10 = [
            Timestamp::from_millis(base),
            Timestamp::from_millis(base + GAP_THRESHOLD_MS + 1),
        ];
        let s2 = TimelineScale::build(&over_10, 40).expect("scale");
        assert_eq!(s2.segments().len(), 2);
        assert_eq!(s2.gap_cols().len(), 1);
    }

    #[test]
    fn overnight_gap_compresses_to_one_cell_and_active_widths_are_proportional() {
        let base = 1_795_700_000_000i64;
        // Morning block: 20 minutes (0..=20).
        // Overnight gap: 12 hours (720 min > 10 min).
        // Next-day block: 60 minutes (740..=800).
        // Duration ratio = 20 : 60 = 1 : 3.
        let times = [
            ts_min(base, 0),
            ts_min(base, 10),
            ts_min(base, 20),
            ts_min(base, 740),
            ts_min(base, 750),
            ts_min(base, 760),
            ts_min(base, 770),
            ts_min(base, 780),
            ts_min(base, 790),
            ts_min(base, 800),
        ];

        // Track = 81 cols -> 1 gap cell + 80 active cells -> 20 cols for seg 0, 1 gap, 60 cols for seg 1.
        // Wait: min 1 each -> extra = 78, 78 * 20/80 = 19.5 -> 20 vs 58 -> widths 21 & 59 (within 1 cell of 1:3).
        // With track = 83 cols -> active = 82, extra = 80 -> 20 & 60 -> widths 21 & 61!
        let scale = TimelineScale::build(&times, 81).expect("scale");
        assert_eq!(scale.segments().len(), 2);
        assert_eq!(scale.gap_cols().len(), 1);

        let seg0 = scale.segments()[0];
        let seg1 = scale.segments()[1];
        let gap_col = scale.gap_cols()[0];
        assert_eq!(seg0.start_col, 0);
        assert_eq!(gap_col, seg0.end_col());
        assert_eq!(seg1.start_col, gap_col + 1);
        assert_eq!(seg1.end_col(), 81);
        assert!(
            seg1.width >= seg0.width * 2 && seg1.width <= seg0.width * 3,
            "expected ~1:3 width split, got seg0={} seg1={}",
            seg0.width,
            seg1.width
        );

        // Any timestamp inside the overnight gap maps to gap_col.
        assert_eq!(scale.time_to_cell(ts_min(base, 300)), gap_col);
        assert!(scale.is_gap_col(gap_col));
        assert!(!scale.is_gap_col(0));

        // Exact cell -> time -> cell roundtrip for EVERY cell including the gap cell!
        for col in 0..scale.track_width() {
            let t = scale.cell_to_time(col);
            assert_eq!(scale.time_to_cell(t), col, "roundtrip failed at col={col}");
        }

        // Timestamps are monotonically non-decreasing across all columns.
        for col in 1..scale.track_width() {
            assert!(scale.cell_to_time(col - 1) <= scale.cell_to_time(col));
        }
    }

    #[test]
    fn narrow_track_coalesces_smallest_gaps_when_gaps_exceed_width() {
        let base = 1_795_700_000_000i64;
        // 5 isolated points with gaps: 15m, 300m, 20m, 600m.
        let times = [
            ts_min(base, 0),
            ts_min(base, 15),
            ts_min(base, 315),
            ts_min(base, 335),
            ts_min(base, 935),
        ];
        // Track width = 5 can hold at most 3 segments + 2 gaps (2*3 - 1 = 5).
        let scale = TimelineScale::build(&times, 5).expect("scale");
        assert_eq!(scale.segments().len(), 3);
        assert_eq!(scale.gap_cols(), &[1, 3]);
        // The two largest gaps (300m and 600m) survived!
        assert_eq!(scale.segments()[0].start, ts_min(base, 0));
        assert_eq!(scale.segments()[0].end, ts_min(base, 15));
        assert_eq!(scale.segments()[1].start, ts_min(base, 315));
        assert_eq!(scale.segments()[1].end, ts_min(base, 335));
        assert_eq!(scale.segments()[2].start, ts_min(base, 935));
        assert_eq!(scale.segments()[2].end, ts_min(base, 935));

        // Range across the whole bar spans first..=last even with 1-cell segments.
        assert_eq!(
            scale.cell_range_to_time_range(4, 0),
            (ts_min(base, 0), ts_min(base, 935))
        );
    }

    #[test]
    fn single_caption_maps_all_cells_to_same_timestamp() {
        let t = Timestamp::from_millis(1_795_703_520_000);
        let scale = TimelineScale::build(&[t], 20).expect("scale");
        assert_eq!(scale.segments().len(), 1);
        assert!(scale.gap_cols().is_empty());
        assert_eq!(scale.cell_to_time(0), t);
        assert_eq!(scale.cell_to_time(19), t);
        assert_eq!(scale.time_to_cell(t), 0);
        assert_eq!(scale.cell_range_to_time_range(2, 10), (t, t));
    }

    #[test]
    fn start_and_range_labels_format_same_day_and_multi_day() {
        let dt = |day: u8, hour: u8, min: u8| -> Timestamp {
            let d = time::Date::from_calendar_date(2026, time::Month::November, day).unwrap();
            let t = time::Time::from_hms(hour, min, 0).unwrap();
            Timestamp::from_millis(d.with_time(t).assume_utc().unix_timestamp() * 1_000)
        };

        let t_morning = dt(29, 9, 12);
        let t_afternoon = dt(29, 14, 35);
        let t_prev_day_start = dt(28, 10, 5);
        let t_prev_day_end = dt(28, 23, 50);

        assert_eq!(
            format_timeline_start(t_morning, t_afternoon, UtcOffset::UTC),
            "09:12"
        );
        assert_eq!(
            format_timeline_start(t_prev_day_start, t_afternoon, UtcOffset::UTC),
            "Nov 28"
        );
        assert_eq!(
            format_timeline_range(t_morning, t_afternoon, t_afternoon, UtcOffset::UTC),
            "09:12–14:35"
        );
        assert_eq!(
            format_timeline_range(
                t_prev_day_start,
                t_prev_day_end,
                t_afternoon,
                UtcOffset::UTC
            ),
            "Nov 28 10:05–23:50"
        );
        assert_eq!(
            format_timeline_range(t_prev_day_end, t_morning, t_afternoon, UtcOffset::UTC),
            "Nov 28 23:50–Nov 29 09:12"
        );
    }

    #[test]
    fn fill_timeline_markers_prioritizes_pinned_or_memo_over_auto_and_ignores_out_of_bounds() {
        let base = 1_795_700_000_000i64;
        let annotations = vec![
            TimelineAnnotation {
                at: ts_min(base, 0),
                kind: KeynoteKind::Auto,
                text: "auto first".to_string(),
                col: 2,
            },
            TimelineAnnotation {
                at: ts_min(base, 1),
                kind: KeynoteKind::Pinned,
                text: "pinned same cell".to_string(),
                col: 2,
            },
            TimelineAnnotation {
                at: ts_min(base, 5),
                kind: KeynoteKind::Auto,
                text: "auto after pinned".to_string(),
                col: 2,
            },
            TimelineAnnotation {
                at: ts_min(base, 10),
                kind: KeynoteKind::Auto,
                text: "auto only".to_string(),
                col: 6,
            },
            TimelineAnnotation {
                at: ts_min(base, 20),
                kind: KeynoteKind::Memo,
                text: "memo end".to_string(),
                col: 9,
            },
            TimelineAnnotation {
                at: ts_min(base, 30),
                kind: KeynoteKind::Pinned,
                text: "out of range".to_string(),
                col: 10,
            },
        ];

        let mut markers = Vec::new();
        fill_timeline_markers(&annotations, 10, &mut markers);
        assert_eq!(markers.len(), 10);
        assert_eq!(markers[0], None);
        assert_eq!(markers[2], Some(MarkerKind::PinnedOrMemo));
        assert_eq!(markers[6], Some(MarkerKind::Auto));
        assert_eq!(markers[9], Some(MarkerKind::PinnedOrMemo));
    }

    #[test]
    fn format_timeline_annotation_formats_all_kinds() {
        let d = time::Date::from_calendar_date(2026, time::Month::November, 29).unwrap();
        let t = time::Time::from_hms(14, 36, 0).unwrap();
        let ts = Timestamp::from_millis(d.with_time(t).assume_utc().unix_timestamp() * 1_000);

        assert_eq!(
            format_timeline_annotation(
                ts,
                KeynoteKind::Pinned,
                "launch date confirmed",
                UtcOffset::UTC
            ),
            "14:36 ★ launch date confirmed"
        );
        assert_eq!(
            format_timeline_annotation(ts, KeynoteKind::Memo, "follow up with ops", UtcOffset::UTC),
            "14:36 Memo follow up with ops"
        );
        assert_eq!(
            format_timeline_annotation(ts, KeynoteKind::Auto, "budget discussion", UtcOffset::UTC),
            "14:36 budget discussion"
        );
    }
}

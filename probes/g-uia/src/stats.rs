//! Pure statistics and classification logic for the G-UIA probe.

use std::fmt;

/// Classification of the `CaptionsTextBlock` Name property without exposing its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// Name string has zero bytes.
    Empty,
    /// Name string is non-empty but contains only whitespace.
    WhitespaceOnly,
    /// Name string matches a known Live Captions idle/status prompt pattern.
    GuidancePlaceholder,
    /// Name string contains non-empty text that is not a known idle prompt.
    NonEmptyText,
}

impl fmt::Display for NameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty"),
            Self::WhitespaceOnly => write!(f, "whitespace_only"),
            Self::GuidancePlaceholder => write!(f, "guidance_placeholder"),
            Self::NonEmptyText => write!(f, "non_empty_text"),
        }
    }
}

/// Classifies a UIA Name string into a privacy-safe category without retaining the text.
pub fn classify_name(raw: &str) -> NameKind {
    if raw.is_empty() {
        return NameKind::Empty;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return NameKind::WhitespaceOnly;
    }

    let lower = trimmed.to_ascii_lowercase();
    let known_guidance_markers = [
        "ready to caption",
        "captions will appear",
        "downloading",
        "setting up",
        "getting ready",
        "live captions",
        "no audio",
        "캡션 준비",
        "자막 준비",
        "자막이 여기에",
        "다운로드",
        "설정하는 중",
        "라이브 캡션",
        "캡션 표시",
        "캡션할 준비",
        "표시할 준비",
        "준비 완료",
        "준비 중",
    ];
    if known_guidance_markers
        .iter()
        .any(|marker| lower.contains(marker) || trimmed.contains(marker))
    {
        return NameKind::GuidancePlaceholder;
    }

    NameKind::NonEmptyText
}

/// Aggregated latency metrics in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencySummary {
    /// Mean latency in milliseconds.
    pub avg_ms: f64,
    /// Median (p50) latency in milliseconds.
    pub p50_ms: f64,
    /// 95th percentile latency in milliseconds.
    pub p95_ms: f64,
    /// 99th percentile latency in milliseconds.
    pub p99_ms: f64,
    /// Maximum observed latency in milliseconds.
    pub max_ms: f64,
}

/// Running accumulator for UIA read measurements.
#[derive(Debug, Default)]
pub struct ReadStats {
    /// Total polling read attempts.
    pub attempts: u64,
    /// Successful reads.
    pub successes: u64,
    /// Failed reads (after optional re-acquire attempt).
    pub failures: u64,
    /// Number of times the cached UIA element had to be re-acquired.
    pub reacquires: u64,
    /// Number of times the caption text changed compared to the previous successful read.
    pub text_changes: u64,
    /// Per-read latencies in microseconds (successful reads).
    latencies_us: Vec<u64>,
    /// Minimum observed text length in UTF-8 bytes.
    pub min_len: Option<usize>,
    /// Maximum observed text length in UTF-8 bytes.
    pub max_len: Option<usize>,
    /// Last observed text length in UTF-8 bytes.
    pub last_len: Option<usize>,
    /// Hash of the previous successful text for change detection without storing text.
    last_hash: Option<u64>,
    /// Classification of the first successful read.
    pub first_name_kind: Option<NameKind>,
    /// Classification of the last successful read.
    pub last_name_kind: Option<NameKind>,
    /// Count of reads classified as `NameKind::Empty`.
    pub empty_reads: u64,
    /// Count of reads classified as `NameKind::WhitespaceOnly`.
    pub whitespace_reads: u64,
    /// Count of reads classified as `NameKind::GuidancePlaceholder`.
    pub guidance_reads: u64,
    /// Count of reads classified as `NameKind::NonEmptyText`.
    pub non_empty_reads: u64,
}

impl ReadStats {
    /// Creates a new accumulator pre-allocated for the expected number of samples.
    pub fn with_capacity(expected_samples: usize) -> Self {
        Self {
            latencies_us: Vec::with_capacity(expected_samples),
            ..Self::default()
        }
    }

    /// Records a successful read without storing the caption text itself.
    pub fn record_success(&mut self, text: &str, latency_us: u64) {
        self.attempts += 1;
        self.successes += 1;
        self.latencies_us.push(latency_us);

        let len = text.len();
        self.min_len = Some(self.min_len.map_or(len, |m| m.min(len)));
        self.max_len = Some(self.max_len.map_or(len, |m| m.max(len)));
        self.last_len = Some(len);

        let kind = classify_name(text);
        if self.first_name_kind.is_none() {
            self.first_name_kind = Some(kind);
        }
        self.last_name_kind = Some(kind);
        match kind {
            NameKind::Empty => self.empty_reads += 1,
            NameKind::WhitespaceOnly => self.whitespace_reads += 1,
            NameKind::GuidancePlaceholder => self.guidance_reads += 1,
            NameKind::NonEmptyText => self.non_empty_reads += 1,
        }

        let hash = fnv1a_64(text.as_bytes());
        if let Some(prev) = self.last_hash {
            if prev != hash {
                self.text_changes += 1;
            }
        }
        self.last_hash = Some(hash);
    }

    /// Records a failed read attempt.
    pub fn record_failure(&mut self) {
        self.attempts += 1;
        self.failures += 1;
    }

    /// Records a cache miss / re-acquire event.
    pub fn record_reacquire(&mut self) {
        self.reacquires += 1;
    }

    /// Computes summary latency metrics across all recorded successful reads.
    pub fn latency_summary(&self) -> Option<LatencySummary> {
        if self.latencies_us.is_empty() {
            return None;
        }
        let mut sorted = self.latencies_us.clone();
        sorted.sort_unstable();

        let sum_us: u128 = sorted.iter().map(|&v| u128::from(v)).sum();
        let avg_ms = (sum_us as f64 / sorted.len() as f64) / 1000.0;
        let p50_ms = percentile_us(&sorted, 50.0) as f64 / 1000.0;
        let p95_ms = percentile_us(&sorted, 95.0) as f64 / 1000.0;
        let p99_ms = percentile_us(&sorted, 99.0) as f64 / 1000.0;
        let max_ms = sorted[sorted.len() - 1] as f64 / 1000.0;

        Some(LatencySummary {
            avg_ms,
            p50_ms,
            p95_ms,
            p99_ms,
            max_ms,
        })
    }
}

/// Computes CPU usage as a percentage of one logical CPU core.
pub fn cpu_percent_of_one_core(cpu_time_ms: f64, wall_time_ms: f64) -> f64 {
    if wall_time_ms <= 0.0 {
        return 0.0;
    }
    (cpu_time_ms / wall_time_ms) * 100.0
}

/// Evaluates the G-UIA gate criteria: successful reads and CPU <= 2.0% of one core.
pub fn evaluate_gate(successes: u64, attempts: u64, cpu_percent: f64) -> bool {
    attempts > 0 && successes > 0 && cpu_percent <= 2.0
}

/// Computes a nearest-rank percentile from a non-empty sorted slice of microsecond samples.
fn percentile_us(sorted: &[u64], pct: f64) -> u64 {
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let rank = ((pct / 100.0) * n as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(n - 1);
    sorted[idx]
}

/// Stable 64-bit FNV-1a hash used only for in-memory text change detection.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_name_distinguishes_empty_guidance_and_text() {
        assert_eq!(classify_name(""), NameKind::Empty);
        assert_eq!(classify_name("   \n\t "), NameKind::WhitespaceOnly);
        assert_eq!(
            classify_name("Ready to caption in English (United States)"),
            NameKind::GuidancePlaceholder
        );
        assert_eq!(
            classify_name("한국어 캡션 준비 완료"),
            NameKind::GuidancePlaceholder
        );
        assert_eq!(
            classify_name("Hello everyone, welcome to the session."),
            NameKind::NonEmptyText
        );
    }

    #[test]
    fn read_stats_tracks_counts_changes_and_percentiles() {
        let mut stats = ReadStats::with_capacity(20);
        for i in 1..=20u64 {
            let text = if i <= 10 { "same" } else { "changed text" };
            stats.record_success(text, i * 100);
        }
        stats.record_failure();
        stats.record_reacquire();

        assert_eq!(stats.attempts, 21);
        assert_eq!(stats.successes, 20);
        assert_eq!(stats.failures, 1);
        assert_eq!(stats.reacquires, 1);
        assert_eq!(stats.text_changes, 1);
        assert_eq!(stats.min_len, Some(4));
        assert_eq!(stats.max_len, Some(12));
        assert_eq!(stats.last_len, Some(12));
        assert_eq!(stats.first_name_kind, Some(NameKind::NonEmptyText));

        let summary = stats.latency_summary().unwrap();
        assert!((summary.avg_ms - 1.05).abs() < 1e-6);
        assert!((summary.p50_ms - 1.0).abs() < 1e-6);
        assert!((summary.p95_ms - 1.9).abs() < 1e-6);
        assert!((summary.max_ms - 2.0).abs() < 1e-6);
    }

    #[test]
    fn cpu_percent_and_gate_evaluation() {
        assert!((cpu_percent_of_one_core(6000.0, 300_000.0) - 2.0).abs() < 1e-9);
        assert!(evaluate_gate(6000, 6000, 1.99));
        assert!(evaluate_gate(6000, 6000, 2.0));
        assert!(!evaluate_gate(6000, 6000, 2.01));
        assert!(!evaluate_gate(0, 10, 0.5));
        assert!(!evaluate_gate(0, 0, 0.0));
    }
}

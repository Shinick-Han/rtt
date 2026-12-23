//! JSONL caption replay source implementing [`rtt_core::CaptionSource`].

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{CaptionEvent, CaptionSink, CaptionSource, StopToken, Timestamp};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ManualClock;

const STOP_POLL_SLICE: Duration = Duration::from_millis(10);

/// Single line of a caption replay JSONL file.
///
/// Format: `{"t_ms": <relative milliseconds>, "event": <CaptionEvent>}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayRecord {
    /// Relative offset in milliseconds from the start of playback.
    pub t_ms: u64,
    /// Caption event to emit at `t_ms`.
    pub event: CaptionEvent,
}

/// Playback pacing mode for [`ReplaySource`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMode {
    /// Emit all records immediately without waiting.
    Immediate,
    /// Sleep according to each record's relative `t_ms` offset while honoring [`StopToken`].
    Realtime,
}

/// Error returned when loading or formatting caption replay JSONL data.
#[derive(Debug, Error)]
pub enum ReplayLoadError {
    /// Failed to read the JSONL file from disk.
    #[error("failed to read replay file: {0}")]
    Io(#[from] std::io::Error),
    /// Failed to parse a specific JSONL line.
    #[error("invalid JSONL at line {line}: {source}")]
    ParseLine {
        /// 1-based line number where parsing failed.
        line: usize,
        /// Underlying JSON deserialization error.
        #[source]
        source: serde_json::Error,
    },
    /// Failed to serialize a replay record to JSON.
    #[error("failed to serialize replay record: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Parses newline-delimited JSON records, ignoring blank lines.
pub fn parse_jsonl(input: &str) -> Result<Vec<ReplayRecord>, ReplayLoadError> {
    let mut records = Vec::new();
    for (idx, raw_line) in input.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let record: ReplayRecord =
            serde_json::from_str(trimmed).map_err(|source| ReplayLoadError::ParseLine {
                line: idx + 1,
                source,
            })?;
        records.push(record);
    }
    Ok(records)
}

/// Loads replay records from a JSONL file on disk.
pub fn load_jsonl_file(path: impl AsRef<Path>) -> Result<Vec<ReplayRecord>, ReplayLoadError> {
    let content = fs::read_to_string(path)?;
    parse_jsonl(&content)
}

/// Serializes replay records into canonical JSONL (one compact JSON object per line).
pub fn format_jsonl(records: &[ReplayRecord]) -> Result<String, ReplayLoadError> {
    let mut out = String::new();
    for record in records {
        let line = serde_json::to_string(record)?;
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// [`CaptionSource`] that replays recorded [`CaptionEvent`] items from memory or JSONL.
#[derive(Debug, Clone)]
pub struct ReplaySource {
    records: Vec<ReplayRecord>,
    mode: ReplayMode,
    clock_sync: Option<(ManualClock, Timestamp)>,
}

impl ReplaySource {
    /// Creates a replay source from an in-memory sequence of records.
    #[must_use]
    pub fn new(records: Vec<ReplayRecord>, mode: ReplayMode) -> Self {
        Self {
            records,
            mode,
            clock_sync: None,
        }
    }

    /// Creates a replay source by parsing a JSONL string.
    pub fn from_jsonl(input: &str, mode: ReplayMode) -> Result<Self, ReplayLoadError> {
        let records = parse_jsonl(input)?;
        Ok(Self::new(records, mode))
    }

    /// Creates a replay source by reading a JSONL file from disk.
    pub fn from_jsonl_file(
        path: impl AsRef<Path>,
        mode: ReplayMode,
    ) -> Result<Self, ReplayLoadError> {
        let records = load_jsonl_file(path)?;
        Ok(Self::new(records, mode))
    }

    /// Optionally synchronizes a [`ManualClock`] to `base_time + record.t_ms` before emitting
    /// each event, useful for deterministic [`ReplayMode::Immediate`] tests.
    #[must_use]
    pub fn with_manual_clock(mut self, clock: ManualClock, base_time: Timestamp) -> Self {
        self.clock_sync = Some((clock, base_time));
        self
    }

    /// Returns the loaded replay records.
    #[must_use]
    pub fn records(&self) -> &[ReplayRecord] {
        &self.records
    }
}

impl CaptionSource for ReplaySource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        let started = Instant::now();

        for record in self.records {
            if stop.is_stopped() {
                return;
            }

            if self.mode == ReplayMode::Realtime {
                let target = started + Duration::from_millis(record.t_ms);
                while !stop.is_stopped() {
                    let now = Instant::now();
                    if now >= target {
                        break;
                    }
                    let remaining = target.saturating_duration_since(now);
                    thread::sleep(remaining.min(STOP_POLL_SLICE));
                }
                if stop.is_stopped() {
                    return;
                }
            }

            if let Some((ref clock, base)) = self.clock_sync {
                let delta = i64::try_from(record.t_ms).unwrap_or(i64::MAX);
                clock.set(base.add_ms(delta));
            }

            sink(record.event);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rtt_core::{Clock, Phase, SentenceId, SentenceUpdate, SourceStatus};

    use super::*;

    fn sample_records() -> Vec<ReplayRecord> {
        vec![
            ReplayRecord {
                t_ms: 0,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
            ReplayRecord {
                t_ms: 25,
                event: CaptionEvent::Sentence(SentenceUpdate {
                    speech_window: None,
                    detected_lang: None,
                    translation: None,
                    native_translation: false,
                    speaker: None,
                    source_speaker: None,
                    audio_origin: None,
                    id: SentenceId(1),
                    text: "Hello there".to_string(),
                    phase: Phase::Open,
                    at: Timestamp::from_millis(1_000),
                }),
            },
            ReplayRecord {
                t_ms: 50,
                event: CaptionEvent::Sentence(SentenceUpdate {
                    speech_window: None,
                    detected_lang: None,
                    translation: None,
                    native_translation: false,
                    speaker: None,
                    source_speaker: None,
                    audio_origin: None,
                    id: SentenceId(1),
                    text: "Hello there.".to_string(),
                    phase: Phase::Closed,
                    at: Timestamp::from_millis(1_025),
                }),
            },
        ]
    }

    #[test]
    fn jsonl_round_trip_and_blank_lines() {
        let records = sample_records();
        let raw = format_jsonl(&records).expect("serialize jsonl");
        let with_blanks = format!("\n{raw}\n   \n");
        let parsed = parse_jsonl(&with_blanks).expect("parse jsonl");
        assert_eq!(parsed, records);
    }

    #[test]
    fn parse_jsonl_reports_line_number_on_error() {
        let input = "{\"t_ms\": 0, \"event\": {\"Status\": \"Ready\"}}\nnot-json\n";
        let err = parse_jsonl(input).expect_err("invalid second line");
        match err {
            ReplayLoadError::ParseLine { line, .. } => assert_eq!(line, 2),
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn replay_immediate_emits_all_events_and_advances_manual_clock() {
        let records = sample_records();
        let clock = ManualClock::from_millis(10_000);
        let source = Box::new(
            ReplaySource::new(records.clone(), ReplayMode::Immediate)
                .with_manual_clock(clock.clone(), Timestamp::from_millis(10_000)),
        );

        let received = Arc::new(Mutex::new(Vec::new()));
        let sink_buf = Arc::clone(&received);
        let stop = StopToken::new();

        source.run(
            Box::new(move |ev| {
                sink_buf.lock().expect("lock").push(ev);
            }),
            stop,
        );

        let emitted = received.lock().expect("lock").clone();
        let expected: Vec<_> = records.into_iter().map(|r| r.event).collect();
        assert_eq!(emitted, expected);
        assert_eq!(clock.now(), Timestamp::from_millis(10_050));
    }

    #[test]
    fn replay_realtime_respects_timing_and_stop_token() {
        let records = vec![
            ReplayRecord {
                t_ms: 0,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
            ReplayRecord {
                t_ms: 40,
                event: CaptionEvent::Status(SourceStatus::Lost {
                    reason: "transient".to_string(),
                }),
            },
            ReplayRecord {
                t_ms: 5_000,
                event: CaptionEvent::Status(SourceStatus::Ready),
            },
        ];

        let source = Box::new(ReplaySource::new(records, ReplayMode::Realtime));
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink_buf = Arc::clone(&received);
        let stop = StopToken::new();
        let stop_trigger = stop.clone();

        let started = Instant::now();
        let handle = thread::spawn(move || {
            source.run(
                Box::new(move |ev| {
                    sink_buf.lock().expect("lock").push(ev);
                }),
                stop,
            );
        });

        thread::sleep(Duration::from_millis(100));
        stop_trigger.stop();
        handle.join().expect("replay thread joined");
        let elapsed = started.elapsed();

        let emitted = received.lock().expect("lock").clone();
        assert_eq!(emitted.len(), 2);
        assert!(
            elapsed >= Duration::from_millis(40) && elapsed < Duration::from_millis(500),
            "expected prompt stop after 2nd event, elapsed={elapsed:?}"
        );
    }
}

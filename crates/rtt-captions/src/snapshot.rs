//! Snapshot JSONL record format (`{"t_ms": 0, "text": "..."}`) for `rtt-capture` and fixtures.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Single timestamped raw Live Captions snapshot line (specification section 7.1, T1.7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRecord {
    /// Relative capture offset in milliseconds from the start of recording.
    pub t_ms: u64,
    /// Raw text read from `CaptionsTextBlock`.
    pub text: String,
}

/// Errors returned while loading or serializing snapshot JSONL files.
#[derive(Debug, Error)]
pub enum SnapshotIoError {
    /// Failed to read or write the snapshot file.
    #[error("snapshot file I/O failed: {0}")]
    Io(#[from] std::io::Error),
    /// Failed to parse a specific JSONL line.
    #[error("invalid snapshot JSONL at line {line}: {source}")]
    ParseLine {
        /// 1-based line number where parsing failed.
        line: usize,
        /// Underlying serde JSON error.
        #[source]
        source: serde_json::Error,
    },
    /// Failed to serialize a snapshot record.
    #[error("failed to serialize snapshot record: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Parses newline-delimited [`SnapshotRecord`] lines, skipping blank lines.
pub fn parse_snapshots_jsonl(input: &str) -> Result<Vec<SnapshotRecord>, SnapshotIoError> {
    let mut records = Vec::new();
    for (idx, line) in input.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec: SnapshotRecord =
            serde_json::from_str(trimmed).map_err(|source| SnapshotIoError::ParseLine {
                line: idx + 1,
                source,
            })?;
        records.push(rec);
    }
    Ok(records)
}

/// Loads [`SnapshotRecord`] entries from a JSONL file on disk.
pub fn load_snapshots_file(path: impl AsRef<Path>) -> Result<Vec<SnapshotRecord>, SnapshotIoError> {
    let content = fs::read_to_string(path)?;
    parse_snapshots_jsonl(&content)
}

/// Formats [`SnapshotRecord`] entries as compact newline-delimited JSON.
pub fn format_snapshots_jsonl(records: &[SnapshotRecord]) -> Result<String, SnapshotIoError> {
    let mut out = String::new();
    for rec in records {
        out.push_str(&serde_json::to_string(rec)?);
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_jsonl_round_trip() {
        let records = vec![
            SnapshotRecord {
                t_ms: 0,
                text: String::new(),
            },
            SnapshotRecord {
                t_ms: 50,
                text: "Hello world.".to_string(),
            },
        ];
        let encoded = format_snapshots_jsonl(&records).expect("serialize");
        let decoded = parse_snapshots_jsonl(&encoded).expect("parse");
        assert_eq!(decoded, records);
    }
}

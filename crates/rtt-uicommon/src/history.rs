//! In-memory caption history index and eviction logic (section 7.3).

use std::collections::HashMap;

use rtt_core::{LogEntry, SentenceId};

/// Maximum number of history entries kept in memory.
pub const MAX_HISTORY_ENTRIES: usize = 2_000;

/// Number of oldest entries evicted once [`MAX_HISTORY_ENTRIES`] is exceeded.
pub const EVICT_BATCH_SIZE: usize = 500;

/// Result of applying a [`LogEntry`] upsert to [`HistoryIndex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertAction {
    /// Replaced an existing row in place at the returned index.
    Replaced {
        /// Zero-based row index inside the model.
        index: usize,
    },
    /// Appended a new row at the end, optionally after evicting oldest rows.
    Appended {
        /// Number of oldest rows removed from the front before appending.
        evicted: usize,
    },
}

/// Tracks the `SentenceId -> model index` mapping and enforces the 2,000-entry cap.
#[derive(Debug, Default)]
pub struct HistoryIndex {
    ids: Vec<SentenceId>,
    by_id: HashMap<SentenceId, usize>,
}

impl HistoryIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of tracked entries.
    #[cfg(test)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Returns `true` when no entries are tracked.
    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Resets the index from a `HistoryLoaded` batch (oldest first), trimming excess oldest items
    /// so the resulting length never exceeds [`MAX_HISTORY_ENTRIES`].
    ///
    /// Returns the slice starting offset into `entries` that was retained.
    pub fn load(&mut self, entries: &[LogEntry]) -> usize {
        self.ids.clear();
        self.by_id.clear();

        let mut start = 0usize;
        while entries.len().saturating_sub(start) > MAX_HISTORY_ENTRIES {
            let drop_count = EVICT_BATCH_SIZE.min(entries.len().saturating_sub(start));
            start = start.saturating_add(drop_count);
        }

        for entry in &entries[start..] {
            if let Some(&existing_idx) = self.by_id.get(&entry.id) {
                self.ids[existing_idx] = entry.id;
            } else {
                let idx = self.ids.len();
                self.ids.push(entry.id);
                self.by_id.insert(entry.id, idx);
            }
        }

        start
    }

    /// Applies an `EntryUpsert` for `id`, returning whether an existing row was replaced
    /// or a new row was appended (with optional front eviction).
    pub fn upsert(&mut self, id: SentenceId) -> UpsertAction {
        if let Some(&index) = self.by_id.get(&id) {
            return UpsertAction::Replaced { index };
        }

        self.ids.push(id);
        let new_index = self.ids.len() - 1;
        self.by_id.insert(id, new_index);

        if self.ids.len() > MAX_HISTORY_ENTRIES {
            let evicted = EVICT_BATCH_SIZE.min(self.ids.len());
            self.ids.drain(0..evicted);
            self.rebuild_map();
            UpsertAction::Appended { evicted }
        } else {
            UpsertAction::Appended { evicted: 0 }
        }
    }

    /// Removes all tracked entries with `id < min_id`, preserving the relative order of
    /// remaining entries, and returns the number of removed entries.
    pub fn retain_from(&mut self, min_id: SentenceId) -> usize {
        let before = self.ids.len();
        self.ids.retain(|&id| id >= min_id);
        let removed = before.saturating_sub(self.ids.len());
        if removed > 0 {
            self.rebuild_map();
        }
        removed
    }

    /// Returns the tracked sentence IDs in display order (oldest first).
    #[cfg(test)]
    #[must_use]
    pub fn ids(&self) -> &[SentenceId] {
        &self.ids
    }

    fn rebuild_map(&mut self) {
        self.by_id.clear();
        for (idx, &id) in self.ids.iter().enumerate() {
            self.by_id.insert(id, idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{EntryState, Timestamp};

    fn dummy_entry(id: u64) -> LogEntry {
        LogEntry {
            id: SentenceId(id),
            at: Timestamp::from_millis(0),
            source: format!("Sentence {id}"),
            translation: Some(format!("문장 {id}")),
            state: EntryState::Done,
            speaker: None,
            lang: None,
        }
    }

    #[test]
    fn upsert_replaces_existing_id_in_place() {
        let mut idx = HistoryIndex::new();
        assert_eq!(
            idx.upsert(SentenceId(1)),
            UpsertAction::Appended { evicted: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(2)),
            UpsertAction::Appended { evicted: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(1)),
            UpsertAction::Replaced { index: 0 }
        );
        assert_eq!(idx.len(), 2);
    }

    #[test]
    fn evicts_oldest_500_when_exceeding_2000() {
        let mut idx = HistoryIndex::new();
        for id in 1..=2_000 {
            assert_eq!(
                idx.upsert(SentenceId(id)),
                UpsertAction::Appended { evicted: 0 }
            );
        }
        assert_eq!(idx.len(), 2_000);

        // 2,001st entry triggers eviction of the oldest 500 -> 1,501 remaining.
        assert_eq!(
            idx.upsert(SentenceId(2_001)),
            UpsertAction::Appended { evicted: 500 }
        );
        assert_eq!(idx.len(), 1_501);
        assert_eq!(idx.ids().first().copied(), Some(SentenceId(501)));
        assert_eq!(idx.ids().last().copied(), Some(SentenceId(2_001)));

        // Lookup still works accurately after eviction.
        assert_eq!(
            idx.upsert(SentenceId(501)),
            UpsertAction::Replaced { index: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(2_001)),
            UpsertAction::Replaced { index: 1_500 }
        );
    }

    #[test]
    fn history_loaded_trims_oversized_initial_batch() {
        let entries: Vec<LogEntry> = (1..=2_300).map(dummy_entry).collect();
        let mut idx = HistoryIndex::new();
        let start = idx.load(&entries);
        assert_eq!(start, 500);
        assert_eq!(idx.len(), 1_800);
        assert_eq!(idx.ids().first().copied(), Some(SentenceId(501)));
        assert_eq!(idx.ids().last().copied(), Some(SentenceId(2_300)));
    }

    #[test]
    fn retain_from_removes_older_ids_and_rebuilds_lookup_map() {
        let mut idx = HistoryIndex::new();
        for id in 1..=4 {
            assert_eq!(
                idx.upsert(SentenceId(id)),
                UpsertAction::Appended { evicted: 0 }
            );
        }
        assert_eq!(idx.retain_from(SentenceId(3)), 2);
        assert_eq!(idx.ids(), &[SentenceId(3), SentenceId(4)]);
        assert_eq!(
            idx.upsert(SentenceId(3)),
            UpsertAction::Replaced { index: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(4)),
            UpsertAction::Replaced { index: 1 }
        );
        assert_eq!(
            idx.upsert(SentenceId(5)),
            UpsertAction::Appended { evicted: 0 }
        );
        assert_eq!(idx.ids(), &[SentenceId(3), SentenceId(4), SentenceId(5)]);
    }
}

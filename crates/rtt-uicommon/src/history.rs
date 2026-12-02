//! In-memory caption history index and eviction logic (section 7.3).

use std::collections::HashMap;

use rtt_core::{LogEntry, SentenceId};

/// Maximum number of history entries kept in memory (`keep-plan` 3.3).
pub const MAX_HISTORY_ENTRIES: usize = 20_000;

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

/// Tracks the `SentenceId -> model index` mapping for live rows, tracks prepended older history
/// rows at the front, and enforces the [`MAX_HISTORY_ENTRIES`] cap.
#[derive(Debug, Default)]
pub struct HistoryIndex {
    older_count: usize,
    ids: Vec<SentenceId>,
    by_id: HashMap<SentenceId, usize>,
}

impl HistoryIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the total number of tracked entries (older + live).
    #[must_use]
    pub fn len(&self) -> usize {
        self.older_count.saturating_add(self.ids.len())
    }

    /// Returns `true` when no entries are tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Resets the index from a `HistoryLoaded` batch (oldest first), trimming excess oldest items
    /// so the resulting length never exceeds [`MAX_HISTORY_ENTRIES`].
    ///
    /// Returns the slice starting offset into `entries` that was retained.
    pub fn load(&mut self, entries: &[LogEntry]) -> usize {
        self.older_count = 0;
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

    /// Prepends up to `incoming_count` older history entries at the front of the model without
    /// exceeding [`MAX_HISTORY_ENTRIES`], shifting live `SentenceId` indices forward.
    ///
    /// Returns the number of entries that fit (`kept <= incoming_count`); the caller should
    /// prepend `&entries[entries.len() - kept..]`.
    pub fn prepend_older(&mut self, incoming_count: usize) -> usize {
        let available = MAX_HISTORY_ENTRIES.saturating_sub(self.len());
        let kept = incoming_count.min(available);
        if kept == 0 {
            return 0;
        }
        self.older_count = self.older_count.saturating_add(kept);
        for idx in self.by_id.values_mut() {
            *idx = idx.saturating_add(kept);
        }
        kept
    }

    /// Applies an `EntryUpsert` for `id`, returning whether an existing row was replaced
    /// or a new row was appended (with optional front eviction).
    pub fn upsert(&mut self, id: SentenceId) -> UpsertAction {
        if let Some(&index) = self.by_id.get(&id) {
            return UpsertAction::Replaced { index };
        }

        let new_index = self.older_count.saturating_add(self.ids.len());
        self.ids.push(id);
        self.by_id.insert(id, new_index);

        let total = self.len();
        if total > MAX_HISTORY_ENTRIES {
            let evicted = EVICT_BATCH_SIZE.min(total);
            let drop_older = evicted.min(self.older_count);
            self.older_count = self.older_count.saturating_sub(drop_older);
            let drop_live = evicted.saturating_sub(drop_older);
            if drop_live > 0 {
                self.ids.drain(0..drop_live);
            }
            self.rebuild_map();
            UpsertAction::Appended { evicted }
        } else {
            UpsertAction::Appended { evicted: 0 }
        }
    }

    /// Removes all prepended older entries and all tracked live entries with `id < min_id`,
    /// preserving the relative order of remaining entries, and returns the number of removed entries.
    pub fn retain_from(&mut self, min_id: SentenceId) -> usize {
        let removed_older = self.older_count;
        self.older_count = 0;
        let before = self.ids.len();
        self.ids.retain(|&id| id >= min_id);
        let removed_live = before.saturating_sub(self.ids.len());
        let removed = removed_older.saturating_add(removed_live);
        if removed > 0 {
            self.rebuild_map();
        }
        removed
    }

    /// Returns the tracked live sentence IDs in display order (oldest first).
    #[cfg(test)]
    #[must_use]
    pub fn ids(&self) -> &[SentenceId] {
        &self.ids
    }

    fn rebuild_map(&mut self) {
        self.by_id.clear();
        for (idx, &id) in self.ids.iter().enumerate() {
            self.by_id.insert(id, self.older_count.saturating_add(idx));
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
            speaker_label: None,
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
    fn evicts_oldest_500_when_exceeding_max_history() {
        let mut idx = HistoryIndex::new();
        let cap = MAX_HISTORY_ENTRIES as u64;
        for id in 1..=cap {
            assert_eq!(
                idx.upsert(SentenceId(id)),
                UpsertAction::Appended { evicted: 0 }
            );
        }
        assert_eq!(idx.len(), MAX_HISTORY_ENTRIES);

        // Next entry triggers eviction of the oldest 500 -> cap - 499 remaining.
        assert_eq!(
            idx.upsert(SentenceId(cap + 1)),
            UpsertAction::Appended {
                evicted: EVICT_BATCH_SIZE
            }
        );
        let expected_len = MAX_HISTORY_ENTRIES - EVICT_BATCH_SIZE + 1;
        assert_eq!(idx.len(), expected_len);
        assert_eq!(
            idx.ids().first().copied(),
            Some(SentenceId(EVICT_BATCH_SIZE as u64 + 1))
        );
        assert_eq!(idx.ids().last().copied(), Some(SentenceId(cap + 1)));

        // Lookup still works accurately after eviction.
        assert_eq!(
            idx.upsert(SentenceId(EVICT_BATCH_SIZE as u64 + 1)),
            UpsertAction::Replaced { index: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(cap + 1)),
            UpsertAction::Replaced {
                index: expected_len - 1
            }
        );
    }

    #[test]
    fn history_loaded_trims_oversized_initial_batch() {
        let total = MAX_HISTORY_ENTRIES + 300;
        let entries: Vec<LogEntry> = (1..=(total as u64)).map(dummy_entry).collect();
        let mut idx = HistoryIndex::new();
        let start = idx.load(&entries);
        assert_eq!(start, EVICT_BATCH_SIZE);
        assert_eq!(idx.len(), total - EVICT_BATCH_SIZE);
        assert_eq!(
            idx.ids().first().copied(),
            Some(SentenceId(EVICT_BATCH_SIZE as u64 + 1))
        );
        assert_eq!(idx.ids().last().copied(), Some(SentenceId(total as u64)));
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

    #[test]
    fn prepend_older_shifts_live_indices_and_caps_at_20000() {
        let mut idx = HistoryIndex::new();
        assert_eq!(
            idx.upsert(SentenceId(1)),
            UpsertAction::Appended { evicted: 0 }
        );
        assert_eq!(
            idx.upsert(SentenceId(2)),
            UpsertAction::Appended { evicted: 0 }
        );

        assert_eq!(idx.prepend_older(10), 10);
        assert_eq!(idx.len(), 12);
        assert_eq!(
            idx.upsert(SentenceId(1)),
            UpsertAction::Replaced { index: 10 }
        );
        assert_eq!(
            idx.upsert(SentenceId(2)),
            UpsertAction::Replaced { index: 11 }
        );

        // Filling up to MAX_HISTORY_ENTRIES clamps incoming older batch cleanly.
        let remaining = MAX_HISTORY_ENTRIES - idx.len();
        assert_eq!(idx.prepend_older(remaining + 250), remaining);
        assert_eq!(idx.len(), MAX_HISTORY_ENTRIES);

        // Appending one more live entry evicts EVICT_BATCH_SIZE from older entries first.
        assert_eq!(
            idx.upsert(SentenceId(3)),
            UpsertAction::Appended {
                evicted: EVICT_BATCH_SIZE
            }
        );
        assert_eq!(idx.len(), MAX_HISTORY_ENTRIES - EVICT_BATCH_SIZE + 1);
        assert_eq!(
            idx.upsert(SentenceId(3)),
            UpsertAction::Replaced {
                index: MAX_HISTORY_ENTRIES - EVICT_BATCH_SIZE
            }
        );

        // retain_from drops all older entries and older live IDs.
        let removed = idx.retain_from(SentenceId(3));
        assert_eq!(removed, MAX_HISTORY_ENTRIES - EVICT_BATCH_SIZE);
        assert_eq!(idx.len(), 1);
        assert_eq!(
            idx.upsert(SentenceId(3)),
            UpsertAction::Replaced { index: 0 }
        );
    }
}

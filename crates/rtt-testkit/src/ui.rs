//! Thread-safe recording [`rtt_core::UiSink`] for tests.

use std::sync::{Arc, Mutex};

use rtt_core::{ComposeId, ComposeState, LogEntry, NotesView, SaveOutcome, UiSink, UiUpdate};

/// [`UiSink`] implementation that records every [`UiUpdate`] in arrival order.
///
/// Cloning a `RecordingUiSink` shares the same underlying recording buffer.
#[derive(Debug, Clone, Default)]
pub struct RecordingUiSink {
    updates: Arc<Mutex<Vec<UiUpdate>>>,
}

impl RecordingUiSink {
    /// Creates an empty recording UI sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a snapshot of all recorded [`UiUpdate`] values in arrival order.
    #[must_use]
    pub fn updates(&self) -> Vec<UiUpdate> {
        let guard = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    }

    /// Returns the number of recorded updates.
    #[must_use]
    pub fn len(&self) -> usize {
        let guard = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        guard.len()
    }

    /// Returns `true` if no updates have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clears all recorded updates.
    pub fn clear(&self) {
        let mut guard = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
    }

    /// Returns all [`LogEntry`] values recorded via [`UiUpdate::EntryUpsert`] in arrival order.
    #[must_use]
    pub fn entries(&self) -> Vec<LogEntry> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::EntryUpsert(entry) => Some(entry),
                _ => None,
            })
            .collect()
    }

    /// Returns all notice strings recorded via [`UiUpdate::Notice`] in arrival order.
    #[must_use]
    pub fn notices(&self) -> Vec<String> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::Notice(msg) => Some(msg),
                _ => None,
            })
            .collect()
    }

    /// Returns all `(ComposeId, ComposeState)` updates recorded via [`UiUpdate::Compose`] in arrival order.
    #[must_use]
    pub fn compose_updates(&self) -> Vec<(ComposeId, ComposeState)> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::Compose { id, state } => Some((id, state)),
                _ => None,
            })
            .collect()
    }

    /// Returns all `(entries, reached_start)` updates recorded via [`UiUpdate::HistoryOlder`].
    #[must_use]
    pub fn history_older_updates(&self) -> Vec<(Vec<LogEntry>, bool)> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::HistoryOlder {
                    entries,
                    reached_start,
                } => Some((entries, reached_start)),
                _ => None,
            })
            .collect()
    }

    /// Returns all [`NotesView`] snapshots recorded via [`UiUpdate::PreviousNote`].
    #[must_use]
    pub fn previous_notes(&self) -> Vec<NotesView> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::PreviousNote(view) => Some(view),
                _ => None,
            })
            .collect()
    }

    /// Returns all [`SaveOutcome`] updates recorded via [`UiUpdate::SaveResult`].
    #[must_use]
    pub fn save_results(&self) -> Vec<SaveOutcome> {
        self.updates()
            .into_iter()
            .filter_map(|u| match u {
                UiUpdate::SaveResult(outcome) => Some(outcome),
                _ => None,
            })
            .collect()
    }
}

impl UiSink for RecordingUiSink {
    fn send(&self, update: UiUpdate) {
        let mut guard = self.updates.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(update);
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use rtt_core::{EntryState, SentenceId, SourceStatus, Timestamp};

    use super::*;

    #[test]
    fn recording_ui_sink_preserves_order_and_supports_clones() {
        let sink = RecordingUiSink::new();
        let observer = sink.clone();

        assert!(observer.is_empty());

        sink.send(UiUpdate::Source(SourceStatus::Ready));
        sink.send(UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(100),
            source: "Hi.".to_string(),
            translation: Some("안녕.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        }));
        sink.send(UiUpdate::Notice("hotkey failed".to_string()));

        assert_eq!(observer.len(), 3);
        assert_eq!(observer.entries().len(), 1);
        assert_eq!(observer.entries()[0].id, SentenceId(1));
        assert_eq!(observer.notices(), vec!["hotkey failed".to_string()]);

        observer.clear();
        assert!(sink.is_empty());
    }

    #[test]
    fn recording_ui_sink_is_usable_from_multiple_threads() {
        let sink = Arc::new(RecordingUiSink::new());
        let mut handles = Vec::new();
        for i in 0..4 {
            let s = Arc::clone(&sink);
            handles.push(thread::spawn(move || {
                s.send(UiUpdate::Notice(format!("worker-{i}")));
            }));
        }
        for h in handles {
            h.join().expect("join");
        }
        assert_eq!(sink.len(), 4);
    }
}

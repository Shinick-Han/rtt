#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Local Markdown note storage and Obsidian/Notion export service (`notes-plan` section 4.5, 5.3).

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rtt_core::{Destination, DestinationLister, NoteEvent, NoteSink, SharedNotesSettings, UiSink};
pub use time::UtcOffset;

/// Background service storing live notes locally as Markdown/JSON and exporting them
/// to configured external destinations (`notes-plan` 4.5).
pub struct NotesService {
    _data_dir: PathBuf,
    _settings: SharedNotesSettings,
    _ui: Arc<dyn UiSink>,
    _utc_offset: UtcOffset,
}

impl fmt::Debug for NotesService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotesService")
            .field("data_dir", &self._data_dir)
            .finish_non_exhaustive()
    }
}

impl NotesService {
    /// Starts the background worker. Never blocks on CLIs.
    #[must_use]
    pub fn start(
        data_dir: PathBuf,
        settings: SharedNotesSettings,
        ui: Arc<dyn UiSink>,
        utc_offset: UtcOffset,
    ) -> Arc<NotesService> {
        Arc::new(Self {
            _data_dir: data_dir,
            _settings: settings,
            _ui: ui,
            _utc_offset: utc_offset,
        })
    }

    /// Flushes local writes, then pending exports for at most `wait`.
    pub fn shutdown(&self, _wait: Duration) {}
}

impl NoteSink for NotesService {
    fn send(&self, _event: NoteEvent) {}
}

impl DestinationLister for NotesService {
    fn list(&self) -> (Vec<Destination>, Vec<String>) {
        (Vec::new(), Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{NoteId, NotesExport, NotesSettings, Timestamp, UiUpdate};

    struct NoopUiSink;

    impl UiSink for NoopUiSink {
        fn send(&self, _update: UiUpdate) {}
    }

    #[test]
    fn nt1_notes_service_skeleton_starts_sends_lists_and_shuts_down() {
        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            export: NotesExport::Off,
        });
        let svc = NotesService::start(
            PathBuf::from("."),
            settings,
            Arc::new(NoopUiSink),
            UtcOffset::UTC,
        );
        svc.send(NoteEvent::Started {
            id: NoteId("20261127-120000".to_string()),
            title: "RTT 2026-11-27 12:00".to_string(),
            started_at: Timestamp::from_millis(1_000),
        });
        let (items, problems) = svc.list();
        assert!(items.is_empty());
        assert!(problems.is_empty());
        svc.shutdown(Duration::from_secs(1));
    }
}

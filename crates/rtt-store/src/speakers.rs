//! Local speaker profile storage `speakers.json` (M3).

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use rtt_core::{SpeakerProfile, SpeakerProfileStore};
use serde_json::Value;

use crate::saved::write_file_atomic;

/// File name of the speaker profiles inside the RTT data directory.
pub const SPEAKERS_FILE_NAME: &str = "speakers.json";

/// [`SpeakerProfileStore`] backed by `<data_dir>/speakers.json`.
#[derive(Debug, Clone)]
pub struct FileSpeakerStore {
    /// RTT data directory holding `speakers.json`.
    pub data_dir: PathBuf,
}

impl FileSpeakerStore {
    /// Creates a store for `<data_dir>/speakers.json`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }
}

impl SpeakerProfileStore for FileSpeakerStore {
    /// A missing file yields no profiles and no notices, and is not created. Malformed items are
    /// skipped with a notice naming their 1-based position; empty or non-finite prototypes are dropped.
    fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>) {
        let raw = match fs::read_to_string(self.data_dir.join(SPEAKERS_FILE_NAME)) {
            Ok(raw) => raw,
            Err(err) if err.kind() == ErrorKind::NotFound => return (Vec::new(), Vec::new()),
            Err(err) => {
                return (
                    Vec::new(),
                    vec![notice(format!(
                        "Could not read speakers.json; speaker profiles not loaded: {err}"
                    ))],
                );
            }
        };
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let items = match serde_json::from_str::<Vec<Value>>(raw) {
            Ok(items) => items,
            Err(err) => {
                return (
                    Vec::new(),
                    vec![notice(format!(
                        "Could not parse speakers.json; speaker profiles not loaded: {err}"
                    ))],
                );
            }
        };

        let mut profiles = Vec::new();
        let mut notices = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            match serde_json::from_value::<SpeakerProfile>(item) {
                Ok(mut profile) => {
                    profile
                        .prototypes
                        .retain(|v| !v.is_empty() && v.iter().all(|x| x.is_finite()));
                    profiles.push(profile);
                }
                Err(err) => notices.push(notice(format!(
                    "Skipped speakers.json entry #{} ({err}).",
                    index + 1
                ))),
            }
        }
        (profiles, notices)
    }

    fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String> {
        fs::create_dir_all(&self.data_dir).map_err(|err| err.to_string())?;
        let json = serde_json::to_string_pretty(profiles).map_err(|err| err.to_string())?;
        write_file_atomic(&self.data_dir.join(SPEAKERS_FILE_NAME), json.as_bytes())
            .map_err(|err| err.to_string())
    }
}

fn notice(text: String) -> String {
    log::warn!("{text}");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::Timestamp;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("rtt-store-speakers-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn profile(name: &str, prototypes: Vec<Vec<f32>>) -> SpeakerProfile {
        SpeakerProfile {
            id: format!("id-{name}"),
            name: name.to_string(),
            prototypes,
            note: None,
            updated_at: Timestamp::from_millis(1_000),
        }
    }

    #[test]
    fn missing_file_loads_empty_without_notices_or_creating_it() {
        let dir = TempDir::new("missing");
        let store = FileSpeakerStore::new(&dir.0);
        assert_eq!(store.load(), (Vec::new(), Vec::new()));
        assert!(!dir.0.join(SPEAKERS_FILE_NAME).exists());
    }

    #[test]
    fn save_creates_dir_and_roundtrips_pretty_json() {
        let dir = TempDir::new("roundtrip");
        let store = FileSpeakerStore::new(dir.0.join("nested"));
        let mut alice = profile("Alice", vec![vec![0.6, 0.8], vec![1.0, 0.0]]);
        alice.note = Some("VP Eng, prefers concise bullets".to_string());
        let profiles = vec![alice, profile("Bob", vec![vec![0.0, 1.0]])];

        store.save(&profiles).expect("save");
        let raw = fs::read_to_string(dir.0.join("nested").join(SPEAKERS_FILE_NAME)).unwrap();
        assert!(raw.starts_with("[\n"), "{raw}");
        assert_eq!(store.load(), (profiles, Vec::new()));
    }

    #[test]
    fn bom_is_accepted() {
        let dir = TempDir::new("bom");
        fs::create_dir_all(&dir.0).unwrap();
        let json = serde_json::to_string(&[profile("Alice", vec![vec![1.0]])]).unwrap();
        fs::write(
            dir.0.join(SPEAKERS_FILE_NAME),
            format!("\u{feff}{json}\r\n"),
        )
        .unwrap();
        let (profiles, notices) = FileSpeakerStore::new(&dir.0).load();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(profiles, vec![profile("Alice", vec![vec![1.0]])]);
    }

    #[test]
    fn corrupt_items_are_skipped_with_1_based_notice_and_bad_prototypes_dropped() {
        let dir = TempDir::new("corrupt");
        fs::create_dir_all(&dir.0).unwrap();
        let raw = r#"[
            {"id": "a", "name": "Alice", "prototypes": [[0.6, 0.8], [], [1e39, 0.0]], "updated_at": 1},
            {"id": "b", "name": 7, "prototypes": [], "updated_at": 1},
            "oops",
            {"id": "c", "name": "Carol", "prototypes": [[1.0]], "note": "PM", "updated_at": 2}
        ]"#;
        fs::write(dir.0.join(SPEAKERS_FILE_NAME), raw).unwrap();
        let (profiles, notices) = FileSpeakerStore::new(&dir.0).load();

        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].name, "Alice");
        assert_eq!(profiles[0].prototypes, vec![vec![0.6, 0.8]]);
        assert_eq!(profiles[1].name, "Carol");
        assert_eq!(profiles[1].note.as_deref(), Some("PM"));
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("entry #2"), "{notices:?}");
        assert!(notices[1].contains("entry #3"), "{notices:?}");
    }

    #[test]
    fn malformed_root_yields_one_notice() {
        let dir = TempDir::new("root");
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(dir.0.join(SPEAKERS_FILE_NAME), "{ broken").unwrap();
        let (profiles, notices) = FileSpeakerStore::new(&dir.0).load();
        assert!(profiles.is_empty());
        assert_eq!(notices.len(), 1);
    }
}

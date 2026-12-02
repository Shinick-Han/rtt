//! Speaker diarization contracts (M3): voice embeddings and persisted speaker profiles.

use serde::{Deserialize, Serialize};

use crate::Timestamp;

/// One named speaker saved in `speakers.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerProfile {
    /// Stable profile identifier.
    pub id: String,
    /// Display name chosen by the user.
    pub name: String,
    /// Representative L2-normalized voice embeddings.
    pub prototypes: Vec<Vec<f32>>,
    /// Optional user-written note injected into prompts while this speaker is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// UTC time of the last profile update.
    pub updated_at: Timestamp,
}

/// Computes speaker embeddings from audio.
pub trait SpeakerEmbedder: Send + Sync {
    /// Ensures model weights are ready (may download on first run). Blocking; call off UI thread.
    ///
    /// # Errors
    /// Returns a user-facing reason when the model cannot be made ready.
    fn warm_up(&self) -> Result<(), String> {
        Ok(())
    }

    /// Returns whether model weights already exist locally without downloading.
    fn is_model_cached(&self) -> bool {
        true
    }

    /// Computes an L2-normalized speaker embedding from 16 kHz mono f32 PCM in [-1.0, 1.0].
    ///
    /// # Errors
    /// Returns a user-facing reason when the embedding cannot be computed.
    fn embed(&self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String>;
}

/// Loads and saves speaker profiles.
pub trait SpeakerProfileStore: Send + Sync {
    /// Loads saved profiles and any non-fatal notices (e.g. skipped malformed items).
    fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>);

    /// Persists profiles to local storage.
    ///
    /// # Errors
    /// Returns a user-facing reason when the profiles cannot be written.
    fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        EntryState, LogEntry, NoteLine, SentenceId, Speaker, SpeakerSummary, UiCommand, UiUpdate,
    };

    fn roundtrip<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(v: &T) {
        let json = serde_json::to_string(v).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), v);
    }

    #[test]
    fn speaker_label_roundtrips_and_is_omitted_when_none() {
        let entry = LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(100),
            source: "hello".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            lang: None,
            speaker_label: None,
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(!json.contains("speaker_label"));
        roundtrip(&entry);
        let labelled = LogEntry {
            speaker_label: Some("Alice".to_string()),
            ..entry
        };
        assert!(serde_json::to_string(&labelled)
            .unwrap()
            .contains(r#""speaker_label":"Alice""#));
        roundtrip(&labelled);

        let line = NoteLine {
            at: Timestamp::from_millis(5),
            speaker: None,
            text: "Ship it.".to_string(),
            speaker_label: None,
        };
        assert!(!serde_json::to_string(&line)
            .unwrap()
            .contains("speaker_label"));
        roundtrip(&line);
        roundtrip(&NoteLine {
            speaker_label: Some("Speaker 2".to_string()),
            ..line
        });
    }

    #[test]
    fn speaker_contract_types_roundtrip() {
        let profile = SpeakerProfile {
            id: "p1".to_string(),
            name: "Alice".to_string(),
            prototypes: vec![vec![0.6, 0.8], vec![1.0, 0.0]],
            note: Some("VP Eng".to_string()),
            updated_at: Timestamp::from_millis(42),
        };
        roundtrip(&profile);
        let no_note = SpeakerProfile {
            note: None,
            ..profile
        };
        assert!(!serde_json::to_string(&no_note).unwrap().contains("note"));
        roundtrip(&no_note);

        let summary = SpeakerSummary {
            cluster_id: 3,
            label: "Alice?".to_string(),
            tentative: true,
            sample_text: "Can we push the release?".to_string(),
        };
        roundtrip(&summary);
        roundtrip(&UiUpdate::Speakers(vec![summary]));
        roundtrip(&UiCommand::RenameSpeaker {
            cluster_id: 3,
            name: "Alice".to_string(),
        });
    }

    #[test]
    fn speaker_embedder_defaults_are_ready() {
        struct Fixed;
        impl SpeakerEmbedder for Fixed {
            fn embed(&self, _pcm: &[f32]) -> Result<Vec<f32>, String> {
                Ok(vec![1.0])
            }
        }
        assert_eq!(Fixed.warm_up(), Ok(()));
        assert!(Fixed.is_model_cached());
        assert_eq!(Fixed.embed(&[0.0]), Ok(vec![1.0]));
    }
}

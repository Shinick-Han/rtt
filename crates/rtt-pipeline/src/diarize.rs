//! Online speaker clustering and saved voice-profile re-identification (M3 `SpeakerTracker`),
//! plus the engine-owned diarization state.

use std::sync::Arc;

use rtt_core::{
    SentenceId, SpeakerEmbedder, SpeakerProfile, SpeakerProfileStore, SpeakerSummary, Timestamp,
};

/// Minimum prototype cosine that binds a new session speaker to a saved profile (M3-P).
pub const PROFILE_CONFIRM_THRESHOLD: f32 = 0.50;

/// Minimum prototype cosine that shows a saved profile as a guess (`Alice?`) (M3-P).
pub const PROFILE_TENTATIVE_THRESHOLD: f32 = 0.42;

/// Minimum centroid cosine that assigns an utterance to an existing session speaker (M3-P).
pub const CLUSTER_MERGE_THRESHOLD: f32 = 0.48;

/// Maximum representative embeddings kept per session speaker and per saved profile.
pub const MAX_PROTOTYPES_PER_PROFILE: usize = 5;

/// Maximum voiced audio per sentence sent to the speaker embedder (ms).
pub const MAX_EMBED_AUDIO_MS: u64 = 8_000;

#[derive(Debug, Clone)]
struct SessionCluster {
    id: u32,
    /// Sum of the member embeddings; its direction is the cluster centroid.
    centroid: Vec<f32>,
    count: usize,
    prototypes: Vec<Vec<f32>>,
    profile_id: Option<String>,
    label: String,
    tentative: bool,
    sentences: Vec<SentenceId>,
    last_text: String,
    last_at: Timestamp,
}

/// Result of [`SpeakerTracker::assign`].
#[derive(Debug, Clone, PartialEq)]
pub struct AssignOutcome {
    /// Session speaker the sentence joined.
    pub cluster_id: u32,
    /// Current label of that speaker.
    pub label: String,
    /// Sentences now labelled `label`: earlier sentences of a speaker that was just recognized,
    /// then the assigned sentence.
    pub updated_sentences: Vec<SentenceId>,
}

/// Result of [`SpeakerTracker::rename_cluster`].
#[derive(Debug, Clone, PartialEq)]
pub struct RenameOutcome {
    /// New label of the renamed speaker.
    pub label: String,
    /// Every session sentence of the renamed speaker, including merged duplicates.
    pub updated_sentences: Vec<SentenceId>,
    /// All saved profiles to persist.
    pub profiles: Vec<SpeakerProfile>,
}

/// Online speaker clustering for the live session plus the saved speaker profiles.
#[derive(Debug, Default)]
pub struct SpeakerTracker {
    profiles: Vec<SpeakerProfile>,
    clusters: Vec<SessionCluster>,
    next_cluster_id: u32,
    next_anon: u32,
}

impl SpeakerTracker {
    /// Creates a tracker with no session speakers and the given saved profiles.
    #[must_use]
    pub fn new(profiles: Vec<SpeakerProfile>) -> Self {
        Self {
            profiles,
            ..Self::default()
        }
    }

    /// Assigns one sentence embedding to a session speaker; `None` when the embedding has no
    /// direction (empty, zero or non-finite).
    pub fn assign(
        &mut self,
        sentence_id: SentenceId,
        embedding: Vec<f32>,
        text: String,
        at: Timestamp,
    ) -> Option<AssignOutcome> {
        let emb = normalized(embedding)?;
        let best = self
            .clusters
            .iter()
            .enumerate()
            .map(|(i, c)| (i, cosine(&emb, &c.centroid)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let mut updated = Vec::new();
        let idx = match best {
            Some((i, score)) if score >= CLUSTER_MERGE_THRESHOLD => {
                let cluster = &mut self.clusters[i];
                add_into(&mut cluster.centroid, &emb);
                cluster.count += 1;
                push_prototype(&mut cluster.prototypes, emb);
                // A steadier centroid gets one more profile check (rescues a noisy first take).
                let unconfirmed = cluster.profile_id.is_none() || cluster.tentative;
                if unconfirmed && matches!(cluster.count, 2 | 3) {
                    if let Some((p, score)) = best_profile(&self.profiles, &cluster.centroid) {
                        if score >= PROFILE_CONFIRM_THRESHOLD {
                            cluster.profile_id = Some(self.profiles[p].id.clone());
                            cluster.label.clone_from(&self.profiles[p].name);
                            cluster.tentative = false;
                            updated.extend_from_slice(&cluster.sentences);
                        }
                    }
                }
                i
            }
            _ => {
                let (profile_id, label, tentative) = match best_profile(&self.profiles, &emb) {
                    Some((p, score)) if score >= PROFILE_CONFIRM_THRESHOLD => {
                        let p = &self.profiles[p];
                        (Some(p.id.clone()), p.name.clone(), false)
                    }
                    Some((p, score)) if score >= PROFILE_TENTATIVE_THRESHOLD => {
                        let p = &self.profiles[p];
                        (Some(p.id.clone()), format!("{}?", p.name), true)
                    }
                    _ => {
                        self.next_anon += 1;
                        (None, format!("Speaker {}", self.next_anon), false)
                    }
                };
                self.next_cluster_id += 1;
                self.clusters.push(SessionCluster {
                    id: self.next_cluster_id,
                    centroid: emb.clone(),
                    count: 1,
                    prototypes: vec![emb],
                    profile_id,
                    label,
                    tentative,
                    sentences: Vec::new(),
                    last_text: String::new(),
                    last_at: at,
                });
                self.clusters.len() - 1
            }
        };
        let cluster = &mut self.clusters[idx];
        cluster.sentences.push(sentence_id);
        cluster.last_text = text;
        cluster.last_at = at;
        updated.push(sentence_id);
        Some(AssignOutcome {
            cluster_id: cluster.id,
            label: cluster.label.clone(),
            updated_sentences: updated,
        })
    }

    /// Names a session speaker: binds it to the saved profile with that name (case-insensitive)
    /// or a new one, adds its voice to the profile and folds other session speakers bound to
    /// the same profile into it. `None` for an empty name or an unknown `cluster_id`.
    pub fn rename_cluster(
        &mut self,
        cluster_id: u32,
        raw_name: &str,
        now: Timestamp,
    ) -> Option<RenameOutcome> {
        let name = raw_name.trim();
        if name.is_empty() || !self.clusters.iter().any(|c| c.id == cluster_id) {
            return None;
        }
        let p = match self
            .profiles
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
        {
            Some(p) => p,
            None => {
                self.profiles.push(SpeakerProfile {
                    id: format!("spk-{}-{}", now.as_millis(), self.profiles.len() + 1),
                    name: name.to_string(),
                    prototypes: Vec::new(),
                    note: None,
                    updated_at: now,
                });
                self.profiles.len() - 1
            }
        };
        let profile_id = self.profiles[p].id.clone();

        let (absorbed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.clusters)
            .into_iter()
            .partition(|c| c.id != cluster_id && c.profile_id.as_ref() == Some(&profile_id));
        self.clusters = kept;
        let cluster = self.clusters.iter_mut().find(|c| c.id == cluster_id)?;
        for other in absorbed {
            add_into(&mut cluster.centroid, &other.centroid);
            cluster.count += other.count;
            for v in other.prototypes {
                push_prototype(&mut cluster.prototypes, v);
            }
            cluster.sentences.extend(other.sentences);
            if other.last_at > cluster.last_at {
                cluster.last_text = other.last_text;
                cluster.last_at = other.last_at;
            }
        }
        cluster.sentences.sort();

        let profile = &mut self.profiles[p];
        for v in &cluster.prototypes {
            push_prototype(&mut profile.prototypes, v.clone());
        }
        profile.updated_at = now;
        cluster.profile_id = Some(profile_id);
        cluster.label.clone_from(&profile.name);
        cluster.tentative = false;

        Some(RenameOutcome {
            label: cluster.label.clone(),
            updated_sentences: cluster.sentences.clone(),
            profiles: self.profiles.clone(),
        })
    }

    /// Session speakers, most recent speaker first.
    #[must_use]
    pub fn summaries(&self) -> Vec<SpeakerSummary> {
        let mut clusters: Vec<&SessionCluster> = self.clusters.iter().collect();
        clusters.sort_by_key(|c| std::cmp::Reverse(c.last_at));
        clusters
            .into_iter()
            .map(|c| SpeakerSummary {
                cluster_id: c.id,
                label: c.label.clone(),
                tentative: c.tentative,
                sample_text: c.last_text.clone(),
            })
            .collect()
    }

    /// Name and profile note of the most recent session speaker when it is a confirmed saved
    /// profile (not `Speaker N` or `Alice?`).
    #[must_use]
    pub fn active_confirmed_speaker(&self) -> Option<(&str, Option<&str>)> {
        let cluster = self.clusters.iter().max_by_key(|c| c.last_at)?;
        if cluster.tentative {
            return None;
        }
        let id = cluster.profile_id.as_ref()?;
        let profile = self.profiles.iter().find(|p| &p.id == id)?;
        Some((profile.name.as_str(), profile.note.as_deref()))
    }

    /// Forgets the session speakers and restarts `Speaker N` numbering; keeps saved profiles.
    pub fn clear_session(&mut self) {
        self.clusters.clear();
        self.next_anon = 0;
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let norms = dot(a, a).sqrt() * dot(b, b).sqrt();
    if norms > 0.0 {
        dot(a, b) / norms
    } else {
        0.0
    }
}

fn normalized(mut v: Vec<f32>) -> Option<Vec<f32>> {
    let norm = dot(&v, &v).sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return None;
    }
    for x in &mut v {
        *x /= norm;
    }
    Some(v)
}

fn add_into(sum: &mut [f32], v: &[f32]) {
    for (s, x) in sum.iter_mut().zip(v) {
        *s += x;
    }
}

/// Best `(profile index, max prototype cosine)` over all saved profiles.
fn best_profile(profiles: &[SpeakerProfile], v: &[f32]) -> Option<(usize, f32)> {
    profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            p.prototypes
                .iter()
                .map(|proto| cosine(v, proto))
                .max_by(f32::total_cmp)
                .map(|score| (i, score))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Adds `v`; past [`MAX_PROTOTYPES_PER_PROFILE`] drops the vector most similar to another one,
/// so the kept set stays diverse.
fn push_prototype(prototypes: &mut Vec<Vec<f32>>, v: Vec<f32>) {
    prototypes.push(v);
    if prototypes.len() <= MAX_PROTOTYPES_PER_PROFILE {
        return;
    }
    let redundancy = |i: usize| {
        prototypes
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, other)| cosine(&prototypes[i], other))
            .fold(f32::MIN, f32::max)
    };
    if let Some(drop) =
        (0..prototypes.len()).max_by(|&a, &b| redundancy(a).total_cmp(&redundancy(b)))
    {
        prototypes.remove(drop);
    }
}

/// Engine-owned diarization state (M3).
pub(crate) struct DiarizeState {
    pub(crate) embedder: Arc<dyn SpeakerEmbedder>,
    pub(crate) store: Arc<dyn SpeakerProfileStore>,
    pub(crate) tracker: SpeakerTracker,
    pub(crate) warm_up_sent: bool,
    pub(crate) downloading: bool,
    pub(crate) ready: bool,
    /// `ClearLive` generation; embeddings dispatched in an older generation are dropped.
    pub(crate) generation: u64,
}

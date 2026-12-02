//! Background vault context helpers (`m2-obsidian-rag-plan` M2-C5): query-term extraction for
//! vault searches and the prompt glossary merge of manual and vault entries.

use rtt_core::{GlossaryEntry, Timestamp};

/// Minimum gap between vault searches when the extracted query changes (M2-C5).
pub const VAULT_REFRESH_COOLDOWN_MS: u64 = 10_000;

/// Maximum number of individual terms sent to one vault search (M2-C5).
pub const VAULT_MAX_QUERY_TERMS: usize = 3;

/// Maximum number of vault glossary entries added to a prompt after the manual entries (M2-C5).
pub const VAULT_PROMPT_GLOSSARY_CAP: usize = 15;

/// Newest note items scanned for query terms.
const QUERY_NOTES: usize = 3;

/// Newest caption lines scanned for query terms and session glossary matches.
pub(crate) const QUERY_CAPTIONS: usize = 5;

// hangul-ok-begin: Korean particles and filler words stripped from Korean caption words
const KOREAN_PARTICLES: [&str; 17] = [
    "에서", "으로", "까지", "부터", "은", "는", "이", "가", "을", "를", "의", "에", "로", "과",
    "와", "도", "만",
];

/// Common Korean filler words never used as query terms (whitespace-separated).
const KOREAN_FILLERS: &str = "그리고 그래서 그런데 근데 그냥 그럼 그러면 이제 지금 오늘 우리 저희 제가 내가 이거 그거 저거 이것 그것 \
    여기 거기 정말 진짜 약간 조금 아니 그게 이게 뭔가 있는 없는 하는 있습니다 없습니다 합니다 입니다 같아요 \
    같은";
// hangul-ok-end

/// Common English words never used as query terms (whitespace-separated, lowercase).
const ENGLISH_STOPWORDS: &str =
    "the and for are but not you your all any can had was one our out has how its may now see who \
    did get let say too use that this with have from they will would there their what when which \
    about been were just like into than then them some could should also very more yeah okay \
    really think know want going because these those here where good right sure well thing \
    things something maybe actually thanks need make much only time even still back great kind \
    mean said doing being does done";

/// Lifecycle of the optional vault context source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VaultPhase {
    /// No vault configured, or the startup glossary load reported a notice (M1-only mode).
    Off,
    /// Vault configured; the glossary load has not been requested yet.
    Idle,
    /// Glossary load in flight.
    Loading,
    /// Glossary loaded; background searches may run.
    Ready,
}

/// Engine-owned vault scheduling state (M2-C5).
pub(crate) struct VaultState {
    pub(crate) phase: VaultPhase,
    pub(crate) glossary: Vec<GlossaryEntry>,
    pub(crate) background: Vec<String>,
    pub(crate) dirty: bool,
    pub(crate) in_flight: bool,
    pub(crate) generation: u64,
    pub(crate) last_query_at: Option<Timestamp>,
    pub(crate) last_query_key: String,
}

impl VaultState {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            phase: if enabled {
                VaultPhase::Idle
            } else {
                VaultPhase::Off
            },
            glossary: Vec::new(),
            background: Vec::new(),
            dirty: true,
            in_flight: false,
            generation: 0,
            last_query_at: None,
            last_query_key: String::new(),
        }
    }

    /// `ClearLive`: drops session background and query history, keeps the vault glossary.
    pub(crate) fn clear_live(&mut self) {
        self.generation += 1;
        self.background.clear();
        self.last_query_key.clear();
        self.last_query_at = None;
        self.dirty = true;
    }
}

/// Extracts up to [`VAULT_MAX_QUERY_TERMS`] individual vault search terms from the topic, the
/// newest note items, and the newest caption lines (`notes` and `recent_captions` oldest-first).
///
/// Known glossary terms (canonical `term` or any alias, case-insensitive, also with Korean
/// particles attached) come first, then Korean words with trailing particles stripped,
/// proper nouns / acronyms / hyphenated words / topic words, and finally lowercase
/// non-stopword words of at least 4 letters.
#[must_use]
pub fn extract_query_terms(
    topic: Option<&str>,
    notes: &[String],
    recent_captions: &[String],
    known_terms: &[GlossaryEntry],
) -> Vec<String> {
    let sources: Vec<(&str, bool)> = topic
        .map(|t| (t, true))
        .into_iter()
        .chain(
            notes
                .iter()
                .rev()
                .take(QUERY_NOTES)
                .map(|n| (n.as_str(), false)),
        )
        .chain(
            recent_captions
                .iter()
                .rev()
                .take(QUERY_CAPTIONS)
                .map(|c| (c.as_str(), false)),
        )
        .collect();
    let known: Vec<(&str, Vec<String>)> = known_terms
        .iter()
        .filter(|e| !e.term.trim().is_empty())
        .map(|e| (e.term.trim(), lowercase_names(e)))
        .collect();

    let mut terms: Vec<String> = Vec::new();
    for (text, _) in &sources {
        let lower = text.to_lowercase();
        for (term, names) in &known {
            if names.iter().any(|n| contains_term(&lower, n)) {
                push_term(&mut terms, term);
            }
        }
    }

    let words: Vec<(bool, String)> = sources
        .iter()
        .flat_map(|(text, is_topic)| {
            tokens(text)
                .into_iter()
                .filter_map(move |(hangul, token, initial)| {
                    classify(hangul, token, initial, *is_topic)
                })
        })
        .collect();
    for strong in [true, false] {
        for (_, word) in words.iter().filter(|(s, _)| *s == strong) {
            // Skip known names (matched above when present) and words already inside a chosen term.
            let lower = word.to_lowercase();
            let covered = known.iter().any(|(_, names)| names.contains(&lower))
                || terms
                    .iter()
                    .any(|t| contains_term(&t.to_lowercase(), &lower));
            if !covered {
                push_term(&mut terms, word);
            }
        }
    }
    terms
}

fn push_term(terms: &mut Vec<String>, word: &str) {
    let lower = word.to_lowercase();
    if terms.len() < VAULT_MAX_QUERY_TERMS && !terms.iter().any(|t| t.to_lowercase() == lower) {
        terms.push(word.to_string());
    }
}

/// Builds the prompt glossary: every manual entry in order, then up to
/// [`VAULT_PROMPT_GLOSSARY_CAP`] vault entries not already in `manual` (case-insensitive on
/// `term`) — entries whose term or alias appears in `active_text` first, then the rest in vault
/// priority order.
#[must_use]
pub fn merge_prompt_glossary(
    manual: &[GlossaryEntry],
    vault: &[GlossaryEntry],
    active_text: &str,
) -> Vec<GlossaryEntry> {
    let active = active_text.to_lowercase();
    let manual_terms: Vec<String> = manual
        .iter()
        .map(|e| e.term.trim().to_lowercase())
        .collect();
    let (promoted, rest): (Vec<&GlossaryEntry>, Vec<&GlossaryEntry>) = vault
        .iter()
        .filter(|e| !manual_terms.contains(&e.term.trim().to_lowercase()))
        .partition(|e| lowercase_names(e).iter().any(|n| contains_term(&active, n)));
    manual
        .iter()
        .cloned()
        .chain(
            promoted
                .into_iter()
                .chain(rest)
                .take(VAULT_PROMPT_GLOSSARY_CAP)
                .cloned(),
        )
        .collect()
}

fn lowercase_names(entry: &GlossaryEntry) -> Vec<String> {
    std::iter::once(&entry.term)
        .chain(&entry.aliases)
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

/// Substring match; an ASCII letter or digit at either end of `needle` must not continue into
/// a neighbouring ASCII letter or digit (so `go` does not match `going`, while Korean particles
/// may follow any term).
fn contains_term(haystack: &str, needle: &str) -> bool {
    let starts_word = needle.starts_with(|c: char| c.is_ascii_alphanumeric());
    let ends_word = needle.ends_with(|c: char| c.is_ascii_alphanumeric());
    haystack.match_indices(needle).any(|(at, _)| {
        let before = haystack[..at].chars().next_back();
        let after = haystack[at + needle.len()..].chars().next();
        !(starts_word && before.is_some_and(|c| c.is_ascii_alphanumeric()))
            && !(ends_word && after.is_some_and(|c| c.is_ascii_alphanumeric()))
    })
}

fn is_hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

/// Splits `text` into `(hangul, run, sentence_initial)`: runs of Hangul syllables and runs of
/// ASCII letters/digits/hyphens, so a Korean particle attached to an English word becomes its
/// own Hangul run.
fn tokens(text: &str) -> Vec<(bool, &str, bool)> {
    let mut out = Vec::new();
    let mut run: Option<(usize, bool)> = None;
    let mut sentence_start = true;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        let class = if is_hangul(c) {
            Some(true)
        } else if c.is_ascii_alphanumeric() || c == '-' {
            Some(false)
        } else {
            None
        };
        if let Some((s, hangul)) = run {
            if class != Some(hangul) {
                out.push((hangul, &text[s..i], sentence_start));
                sentence_start = false;
                run = None;
            }
        }
        if matches!(c, '.' | '?' | '!') {
            sentence_start = true;
        }
        if run.is_none() {
            run = class.map(|hangul| (i, hangul));
        }
    }
    out
}

/// Returns `(strong, word)` for a usable query word. The capital of a sentence-initial word
/// does not make it a proper noun (`Sounds good.`).
fn classify(hangul: bool, token: &str, initial: bool, is_topic: bool) -> Option<(bool, String)> {
    if hangul {
        let stem = strip_particle(token);
        return (stem.chars().count() >= 2
            && !KOREAN_FILLERS.split_whitespace().any(|w| w == stem))
        .then(|| (true, stem.to_string()));
    }
    let word = token.trim_matches('-');
    let len = word.len();
    if len < 3
        || !word.chars().any(|c| c.is_ascii_alphabetic())
        || ENGLISH_STOPWORDS
            .split_whitespace()
            .any(|w| w.eq_ignore_ascii_case(word))
    {
        return None;
    }
    let capitalized = word
        .chars()
        .skip(usize::from(initial))
        .any(|c| c.is_ascii_uppercase());
    if is_topic || capitalized || word.contains('-') {
        Some((true, word.to_string()))
    } else {
        (len >= 4).then(|| (false, word.to_string()))
    }
}

fn strip_particle(word: &str) -> &str {
    KOREAN_PARTICLES
        .iter()
        .find_map(|p| {
            word.strip_suffix(p)
                .filter(|stem| stem.chars().count() >= 2)
        })
        .unwrap_or(word)
}

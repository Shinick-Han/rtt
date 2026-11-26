//! Caption text preprocessing and similarity matching.
//!
//! Portions of this module (the four preprocessing regex rules, `replace_newlines`,
//! `is_cj_char`, `levenshtein_distance`, `similarity`, and `is_same_sentence` / `IsOverwrite`
//! criteria) are ported from `SakiRinn/LiveCaptions-Translator`:
//! - Source: <https://github.com/SakiRinn/LiveCaptions-Translator>
//! - Files: `src/utils/RegexPatterns.cs`, `src/utils/TextUtil.cs`, `src/Translator.cs`
//! - License: Apache-2.0

use std::sync::OnceLock;

use regex::Regex;

/// UTF-8 byte length threshold used by `replace_newlines` (from `TextUtil.MEDIUM_THRESHOLD`).
pub const MEDIUM_THRESHOLD: usize = 40;

/// Minimum normalized edit-distance similarity for treating two snapshots as the same sentence
/// (from `TextUtil.SIM_THRESHOLD`).
pub const SIM_THRESHOLD: f64 = 0.6;

/// Preprocesses raw text from Windows Live Captions before sentence segmentation.
///
/// Applies the four ported preprocessing rules (acronym dot removal, acronym-with-word spacing,
/// Latin punctuation spacing, CJ punctuation spacing), common dotted abbreviation dot removal
/// (such as `U.S.` and `e.g.`), `replace_newlines`, and whitespace normalization.
#[must_use]
pub fn preprocess_caption(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }

    let normalized_lf = raw.replace("\r\n", "\n").replace('\r', "\n");
    let step1 = apply_acronym_rules(&normalized_lf);
    let step2 = apply_abbreviation_rules(&step1);
    let step3 = apply_punctuation_space(&step2);
    let step4 = cj_punctuation_space_re().replace_all(&step3, "$1");
    let step5 = replace_newlines(&step4, MEDIUM_THRESHOLD);
    collapse_whitespace(&step5)
}

/// Replaces newlines inside a caption block with periods or em-dashes depending on line byte
/// length and whether the line ends with a CJ character (ported from `TextUtil.ReplaceNewlines`).
#[must_use]
pub fn replace_newlines(text: &str, byte_threshold: usize) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if lines.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(text.len() + lines.len() * 2);
    for (idx, line) in lines.iter().enumerate() {
        out.push_str(line);
        if idx + 1 == lines.len() {
            continue;
        }
        let Some(last_char) = line.chars().last() else {
            continue;
        };
        if is_sentence_terminator(last_char) {
            if !is_cj_char(last_char) {
                out.push(' ');
            }
        } else if line.len() >= byte_threshold {
            out.push_str(if is_cj_char(last_char) { "。" } else { ". " });
        } else {
            out.push_str(if is_cj_char(last_char) {
                "——"
            } else {
                "—"
            });
        }
    }
    out
}

/// Returns `true` if `ch` is a Chinese/Japanese character or CJ punctuation mark
/// (ported from `TextUtil.isCJChar`).
#[must_use]
pub fn is_cj_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{3000}'..='\u{303F}'
            | '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{3200}'..='\u{32FF}'
            | '\u{3300}'..='\u{33FF}'
    )
}

/// Computes the character-level Levenshtein edit distance between two strings
/// (ported from `TextUtil.LevenshteinDistance`).
#[must_use]
pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let mut s1: Vec<char> = a.chars().collect();
    let mut s2: Vec<char> = b.chars().collect();
    if s1.is_empty() {
        return s2.len();
    }
    if s2.is_empty() {
        return s1.len();
    }
    if s1.len() > s2.len() {
        std::mem::swap(&mut s1, &mut s2);
    }

    let len1 = s1.len();
    let mut previous: Vec<usize> = (0..=len1).collect();
    let mut current = vec![0usize; len1 + 1];

    for (j, &c2) in s2.iter().enumerate() {
        current[0] = j + 1;
        for (i, &c1) in s1.iter().enumerate() {
            let cost = usize::from(c1 != c2);
            current[i + 1] = (current[i] + 1)
                .min(previous[i + 1] + 1)
                .min(previous[i] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[len1]
}

/// Computes normalized similarity in `[0.0, 1.0]` between two strings
/// (ported from `TextUtil.Similarity`).
#[must_use]
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.starts_with(b) || b.starts_with(a) {
        return 1.0;
    }
    let len_a = a.chars().count();
    let len_b = b.chars().count();
    let max_len = len_a.max(len_b);
    if max_len == 0 {
        return 1.0;
    }
    let distance = levenshtein_distance(a, b);
    1.0 - (distance as f64 / max_len as f64)
}

/// Returns `true` when two caption sentences represent the same underlying sentence
/// (ported from `Translator.IsOverwrite`): prefix match, or Levenshtein similarity > 0.6
/// after truncating both strings to the shorter length.
#[must_use]
pub fn is_same_sentence(a: &str, b: &str) -> bool {
    let norm_a = strip_trailing_eos(a.trim());
    let norm_b = strip_trailing_eos(b.trim());
    if norm_a.is_empty() || norm_b.is_empty() {
        return false;
    }
    if norm_a.starts_with(norm_b) || norm_b.starts_with(norm_a) {
        return true;
    }

    let min_chars = norm_a.chars().count().min(norm_b.chars().count());
    let trunc_a: String = norm_a.chars().take(min_chars).collect();
    let trunc_b: String = norm_b.chars().take(min_chars).collect();
    similarity(&trunc_a, &trunc_b) > SIM_THRESHOLD
}

/// Conservatively identifies known Windows Live Captions idle/setup placeholder strings.
///
/// Used only before the first real caption arrives so startup guidance prompts observed in
/// G-UIA are folded into the S7 startup baseline instead of emitted as spoken sentences.
#[must_use]
pub fn is_idle_guidance_text(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let known_phrases = [
        "ready to caption",
        "captions will appear",
        "downloading speech",
        "downloading language",
        "setting up live captions",
        "getting ready to caption",
        "live captions is ready",
        // hangul-ok-begin: B-4 Korean Windows Live Captions idle/setup placeholder strings
        "캡션 준비",
        "자막 준비",
        "자막이 여기에",
        "캡션을 표시할 준비",
        "캡션 표시 준비",
        "라이브 캡션을 설정",
        "음성 파일 다운로드",
        // hangul-ok-end
    ];
    known_phrases
        .iter()
        .any(|phrase| lower.contains(phrase) || trimmed.contains(phrase))
}

/// Returns `true` if `ch` is a sentence-ending punctuation character.
#[must_use]
pub(crate) fn is_sentence_terminator(ch: char) -> bool {
    matches!(ch, '.' | '?' | '!' | '。' | '？' | '！')
}

/// Collapses all whitespace runs into a single ASCII space and trims leading/trailing spaces.
#[must_use]
pub(crate) fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn strip_trailing_eos(text: &str) -> &str {
    text.trim_end_matches(['.', '?', '!', '。', '？', '！'])
}

/// Applies the `Acronym` and `AcronymWithWords` rules from `RegexPatterns.cs`.
///
/// Rust's `regex` crate does not support lookahead, so we inspect the byte immediately following
/// each `([A-Z])\s*\.\s*([A-Z])` match to preserve the exact lookahead semantics.
fn apply_acronym_rules(input: &str) -> String {
    let re = acronym_pair_re();

    // Pass 1 (`Acronym`): `([A-Z])\s*\.\s*([A-Z])(?![A-Za-z]+)` -> `$1$2` (iterate for `U.S.A.`).
    let mut text = input.to_string();
    loop {
        let mut out = String::with_capacity(text.len());
        let mut last_end = 0usize;
        let mut changed = false;

        for caps in re.captures_iter(&text) {
            let Some(m) = caps.get(0) else {
                continue;
            };
            let next_is_alpha = text[m.end()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic());
            if !next_is_alpha {
                out.push_str(&text[last_end..m.start()]);
                if let (Some(c1), Some(c2)) = (caps.get(1), caps.get(2)) {
                    out.push_str(c1.as_str());
                    out.push_str(c2.as_str());
                }
                last_end = m.end();
                changed = true;
            }
        }
        if !changed {
            break;
        }
        out.push_str(&text[last_end..]);
        text = out;
    }

    // Pass 2 (`AcronymWithWords`): `([A-Z])\s*\.\s*([A-Z])(?=[A-Za-z]+)` -> `$1 $2`.
    let mut out = String::with_capacity(text.len());
    let mut last_end = 0usize;
    for caps in re.captures_iter(&text) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        let next_is_alpha = text[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
        if next_is_alpha {
            out.push_str(&text[last_end..m.start()]);
            if let (Some(c1), Some(c2)) = (caps.get(1), caps.get(2)) {
                out.push_str(c1.as_str());
                out.push(' ');
                out.push_str(c2.as_str());
            }
            last_end = m.end();
        }
    }
    out.push_str(&text[last_end..]);
    out
}

/// Removes dots from common non-terminal abbreviations (`e.g.`, `i.e.`, titles, mid-sentence `US.`).
fn apply_abbreviation_rules(input: &str) -> String {
    let s1 = latin_abbrev_re().replace_all(input, "$1$2");
    let s2 = title_abbrev_re().replace_all(&s1, "$1$2");
    let s3 = acronym_trailing_dot_re().replace_all(&s2, "$1$2");
    s3.into_owned()
}

/// Applies `PunctuationSpace` (`\s*([.!?,])\s*` -> `$1 `) while preserving `.` and `,` inside
/// numbers such as `3.14` or `1,000`.
fn apply_punctuation_space(input: &str) -> String {
    let re = punctuation_space_re();
    let mut out = String::with_capacity(input.len() + 8);
    let mut last_end = 0usize;

    for caps in re.captures_iter(input) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        let Some(punc) = caps.get(1) else {
            continue;
        };
        let punc_str = punc.as_str();
        let prev_is_digit = input[..m.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit());
        let next_is_digit = input[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());

        if matches!(punc_str, "." | ",") && prev_is_digit && next_is_digit && m.as_str() == punc_str
        {
            continue;
        }

        out.push_str(&input[last_end..m.start()]);
        out.push_str(punc_str);
        out.push(' ');
        last_end = m.end();
    }
    out.push_str(&input[last_end..]);
    out
}

fn acronym_pair_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"([A-Z])\s*\.\s*([A-Z])").unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

fn latin_abbrev_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b([eEiI])\s*\.\s*([gGeE])\s*\.")
            .unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

fn title_abbrev_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(Mr|Mrs|Ms|Dr|Prof|Sr|Jr|St|vs)\.(\s+[A-Za-z0-9])")
            .unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

fn acronym_trailing_dot_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(US|UK|USA|UN|EU|PhD)\.(\s+[a-z0-9]|\s*,)")
            .unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

fn punctuation_space_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\s*([.!?,])\s*").unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

fn cj_punctuation_space_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\s*([。！？，、])\s*").unwrap_or_else(|_| unreachable!("valid static regex"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acronym_and_abbreviations_do_not_split_sentences() {
        assert_eq!(
            preprocess_caption("The U.S. economy grew, e.g. in tech."),
            "The US economy grew, eg in tech."
        );
        assert_eq!(
            preprocess_caption("We visited the U.S.A. yesterday."),
            "We visited the USA yesterday."
        );
        assert_eq!(
            preprocess_caption("He moved to the U.S."),
            "He moved to the US."
        );
        assert_eq!(
            preprocess_caption("The U.S. President spoke."),
            "The US President spoke."
        );
        assert_eq!(
            preprocess_caption("Dr. Smith met Prof. Lee, i.e. the chair."),
            "Dr Smith met Prof Lee, ie the chair."
        );
        assert_eq!(preprocess_caption("U.S.Army"), "US Army");
    }

    #[test]
    fn punctuation_spacing_preserves_decimals_and_handles_cj() {
        assert_eq!(
            preprocess_caption("Hello , world !  How are you ?"),
            "Hello, world! How are you?"
        );
        assert_eq!(
            preprocess_caption("Pi is 3.14 and cost is 1,000 dollars."),
            "Pi is 3.14 and cost is 1,000 dollars."
        );
        assert_eq!(
            preprocess_caption("こんにちは 、 世界 。 元気 ？"),
            "こんにちは、世界。元気？"
        );
    }

    #[test]
    fn replace_newlines_short_and_long_lines() {
        assert_eq!(
            replace_newlines("Hello world\nHow are you", MEDIUM_THRESHOLD),
            "Hello world—How are you"
        );
        let long_line = "This first line is definitely longer than forty bytes";
        assert_eq!(
            replace_newlines(&format!("{long_line}\nNext line"), MEDIUM_THRESHOLD),
            format!("{long_line}. Next line")
        );
        assert_eq!(replace_newlines("\n\n  \n", MEDIUM_THRESHOLD), "");
    }

    #[test]
    fn similarity_and_is_same_sentence_match_reference_rules() {
        assert_eq!(levenshtein_distance("kitten", "sitting"), 3);
        assert!((similarity("Hello", "Hello world") - 1.0).abs() < 1e-9);
        assert!(is_same_sentence("I think.", "I think we should go"));
        assert!(is_same_sentence("See the cat.", "See the hat."));
        assert!(!is_same_sentence("Completely different.", "Nothing alike."));
    }

    #[test]
    fn idle_guidance_classifier_is_conservative() {
        assert!(is_idle_guidance_text(
            "Ready to caption in English (United States)"
        ));
        assert!(is_idle_guidance_text("캡션 표시 준비 완료"));
        assert!(!is_idle_guidance_text("Hello everyone, welcome back."));
        assert!(!is_idle_guidance_text(""));
    }
}

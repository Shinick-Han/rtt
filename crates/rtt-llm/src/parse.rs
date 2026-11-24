//! Response cleanup and structured reply parsing (section 7.2, T2.4).

use std::sync::OnceLock;

use regex::Regex;
use rtt_core::{ReplyPair, ReplySet};

/// Marker emoji used to wrap source sentences in translation prompts.
pub(crate) const TRANSLATE_MARKER: char = '🔤';

/// Cleans a raw translation response by removing marker emojis and trimming whitespace.
#[must_use]
pub(crate) fn clean_translation(raw: &str) -> String {
    raw.replace(TRANSLATE_MARKER, "").trim().to_string()
}

fn label_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(?:line|reply|option)\s*\d+\s*[:.)\-]\s*").ok())
        .as_ref()
}

/// Parses a streamed reply suggestion response into a structured [`ReplySet`].
///
/// Rules (implementation plan section 7.2):
/// 1. Discard blank lines.
/// 2. Strip leading labels matching `^(?:line|reply|option)\s*\d+\s*[:.)-]\s*`
///    (case-insensitive).
/// 3. Strip leading `▶` from the first non-empty line to produce `target_en`.
/// 4. Use the second line as `target_ko`.
/// 5. Group subsequent pairs of lines into [`ReplyPair`] entries.
/// 6. Return `None` if fewer than one reply pair is produced.
#[must_use]
pub fn parse_reply(raw: &str) -> Option<ReplySet> {
    let re = label_regex();
    let mut lines: Vec<String> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let without_label = match re {
            Some(regex) => regex.replace(trimmed, ""),
            None => std::borrow::Cow::Borrowed(trimmed),
        };
        let cleaned = without_label.trim();
        if !cleaned.is_empty() {
            lines.push(cleaned.to_string());
        }
    }

    if lines.len() < 4 {
        return None;
    }

    let target_en = lines[0]
        .strip_prefix('▶')
        .unwrap_or(&lines[0])
        .trim()
        .to_string();
    if target_en.is_empty() {
        return None;
    }

    let target_ko = lines[1].clone();
    let mut replies = Vec::new();
    let (pairs, _remainder) = lines[2..].as_chunks::<2>();
    for [en, ko] in pairs {
        replies.push(ReplyPair {
            en: en.clone(),
            ko: ko.clone(),
        });
    }

    if replies.is_empty() {
        return None;
    }

    Some(ReplySet {
        target_en,
        target_ko,
        replies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_translation_removes_markers_and_whitespace() {
        assert_eq!(clean_translation("  🔤 와, 빠르네. 🔤 \n"), "와, 빠르네.");
        assert_eq!(clean_translation("🔤그냥 번역🔤"), "그냥 번역");
        assert_eq!(clean_translation("  hello world  "), "hello world");
    }

    #[test]
    fn parse_reply_valid_eight_lines() {
        let raw = "\
▶ Are we queuing another match right now?
우리 지금 한 판 더 돌리는 거야?
Yeah, I'm down for one more.
응, 나 한 판 더 할래.
Give me two minutes to grab water.
물 좀 떠 오게 2분만 줘.
I gotta head out after this one.
난 이번 판 끝나고 가야 해.";

        let parsed = parse_reply(raw).expect("valid 8-line reply");
        assert_eq!(parsed.target_en, "Are we queuing another match right now?");
        assert_eq!(parsed.target_ko, "우리 지금 한 판 더 돌리는 거야?");
        assert_eq!(
            parsed.replies,
            vec![
                ReplyPair {
                    en: "Yeah, I'm down for one more.".to_string(),
                    ko: "응, 나 한 판 더 할래.".to_string(),
                },
                ReplyPair {
                    en: "Give me two minutes to grab water.".to_string(),
                    ko: "물 좀 떠 오게 2분만 줘.".to_string(),
                },
                ReplyPair {
                    en: "I gotta head out after this one.".to_string(),
                    ko: "난 이번 판 끝나고 가야 해.".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parse_reply_strips_mixed_labels_and_blank_lines() {
        let raw = "\
Line 1: ▶ Did you see that clutch play?

line 2) 방금 그 클러치 플레이 봤어?

Reply 1: That was insane!
Option 1 - 진짜 미쳤더라!

REPLY 2. No way you pulled that off.
reply 2: 그걸 해내다니 말이 안 돼.

option 3) Clip that immediately.
Line 8 - 당장 클립 따 놔.
";

        let parsed = parse_reply(raw).expect("labeled reply");
        assert_eq!(parsed.target_en, "Did you see that clutch play?");
        assert_eq!(parsed.target_ko, "방금 그 클러치 플레이 봤어?");
        assert_eq!(parsed.replies.len(), 3);
        assert_eq!(parsed.replies[0].en, "That was insane!");
        assert_eq!(parsed.replies[0].ko, "진짜 미쳤더라!");
        assert_eq!(parsed.replies[1].en, "No way you pulled that off.");
        assert_eq!(parsed.replies[1].ko, "그걸 해내다니 말이 안 돼.");
        assert_eq!(parsed.replies[2].en, "Clip that immediately.");
        assert_eq!(parsed.replies[2].ko, "당장 클립 따 놔.");
    }

    #[test]
    fn parse_reply_rejects_too_few_lines_and_single_korean_notice() {
        // Single Korean fallback line
        assert_eq!(parse_reply("알아들을 수 있는 내용이 없어."), None);

        // Only target_en + target_ko (0 pairs)
        assert_eq!(parse_reply("▶ Hello there.\n안녕."), None);

        // 3 lines (incomplete first pair -> 0 pairs)
        assert_eq!(parse_reply("▶ Hello there.\n안녕.\nHey!"), None);

        // Empty input
        assert_eq!(parse_reply("   \n\n  "), None);
    }

    #[test]
    fn parse_reply_accepts_one_or_two_pairs_and_ignores_trailing_odd_line() {
        let raw = "\
▶ Ready?
준비됐어?
Always ready.
언제든 준비됐지.
Stray trailing line";

        let parsed = parse_reply(raw).expect("one complete pair");
        assert_eq!(parsed.target_en, "Ready?");
        assert_eq!(parsed.target_ko, "준비됐어?");
        assert_eq!(parsed.replies.len(), 1);
        assert_eq!(parsed.replies[0].en, "Always ready.");
        assert_eq!(parsed.replies[0].ko, "언제든 준비됐지.");
    }
}

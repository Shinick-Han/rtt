//! Response cleanup and structured reply parsing (section 7.2, T2.4).

use std::sync::OnceLock;

use regex::Regex;
use rtt_core::{ActionItem, BriefOutput, LlmError, ReplyPair, ReplySet};
use serde_json::Value;

/// Maximum number of keynote items kept per batch (`notes-plan` N-L5).
pub const MAX_KEYNOTE_ITEMS: usize = 5;

/// Maximum character length of a single keynote item (`notes-plan` N-L5).
pub const MAX_KEYNOTE_ITEM_CHARS: usize = 200;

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

/// Parses a streamed reply suggestion response into a structured [`ReplySet`] (`lang-plan` 4.2 L-3).
///
/// Rules:
/// 1. Discard blank lines.
/// 2. Strip leading labels matching `^(?:line|reply|option)\s*\d+\s*[:.)-]\s*`
///    (case-insensitive) in both modes.
/// 3. Strip leading `▶` from the first non-empty line to produce `target_text`.
/// 4. When `glossed` is `true`, use the second line as `target_gloss` (`Some`) and group
///    subsequent pairs of lines into [`ReplyPair`] entries with `gloss: Some(...)`.
/// 5. When `glossed` is `false`, set `target_gloss: None` and treat each subsequent line as
///    a single [`ReplyPair`] entry with `gloss: None`.
/// 6. Return `None` if fewer than one reply is produced.
#[must_use]
pub fn parse_reply(raw: &str, glossed: bool) -> Option<ReplySet> {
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

    let min_lines = if glossed { 4 } else { 2 };
    if lines.len() < min_lines {
        return None;
    }

    let target_text = lines[0]
        .strip_prefix('▶')
        .unwrap_or(&lines[0])
        .trim()
        .to_string();
    if target_text.is_empty() {
        return None;
    }

    if glossed {
        let target_gloss = lines[1].clone();
        let mut replies = Vec::new();
        let (pairs, _remainder) = lines[2..].as_chunks::<2>();
        for [text, gloss] in pairs {
            replies.push(ReplyPair {
                text: text.clone(),
                gloss: Some(gloss.clone()),
            });
        }

        if replies.is_empty() {
            return None;
        }

        Some(ReplySet {
            target_text,
            target_gloss: Some(target_gloss),
            replies,
        })
    } else {
        let replies: Vec<ReplyPair> = lines[1..]
            .iter()
            .map(|text| ReplyPair {
                text: text.clone(),
                gloss: None,
            })
            .collect();

        if replies.is_empty() {
            return None;
        }

        Some(ReplySet {
            target_text,
            target_gloss: None,
            replies,
        })
    }
}

/// Parses raw LLM keynote output according to `notes-plan` N-L5.
///
/// Rules:
/// 1. If the trimmed response is empty or `"NONE"` (case-insensitive), returns an empty list.
/// 2. Only lines starting with `"- "`, `"* "`, or `"• "` are accepted; the marker is stripped.
/// 3. At most 5 items are kept (6th and beyond are discarded).
/// 4. Each item is truncated to at most 200 characters.
#[must_use]
pub fn parse_keynotes(raw: &str) -> Vec<String> {
    let whole = raw.trim();
    if whole.is_empty() || whole.eq_ignore_ascii_case("NONE") {
        return Vec::new();
    }

    let mut items = Vec::with_capacity(MAX_KEYNOTE_ITEMS);
    for line in raw.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "));
        let Some(content) = rest else {
            continue;
        };
        let cleaned = content.trim();
        if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("NONE") {
            continue;
        }
        let truncated: String = cleaned.chars().take(MAX_KEYNOTE_ITEM_CHARS).collect();
        let final_text = truncated.trim().to_string();
        if !final_text.is_empty() {
            items.push(final_text);
            if items.len() >= MAX_KEYNOTE_ITEMS {
                break;
            }
        }
    }

    items
}

/// Parses and normalizes raw LLM summary Markdown according to `notes-plan` N-L5.
///
/// Rules:
/// 1. Trims surrounding whitespace; returns `Err(LlmError::BadResponse)` if empty.
/// 2. Downgrades any level-1 Markdown heading (`# ...`) outside fenced code blocks
///    to level-2 (`## ...`).
pub fn parse_summary(raw: &str) -> Result<String, LlmError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LlmError::BadResponse("empty summary response".to_string()));
    }

    let mut in_fence = false;
    let mut out_lines = Vec::new();
    for line in trimmed.lines() {
        let start_trimmed = line.trim_start();
        if start_trimmed.starts_with("```") || start_trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out_lines.push(line.to_string());
            continue;
        }
        if !in_fence {
            if let Some(rest) = start_trimmed.strip_prefix("# ") {
                out_lines.push(format!("## {rest}"));
                continue;
            }
            if start_trimmed == "#" {
                out_lines.push("##".to_string());
                continue;
            }
        }
        out_lines.push(line.to_string());
    }

    let normalized = out_lines.join("\n").trim().to_string();
    if normalized.is_empty() {
        return Err(LlmError::BadResponse("empty summary response".to_string()));
    }
    Ok(normalized)
}

/// Strictly parses a structured meeting brief JSON response (`review-plan` 3.1 R-3, 4.5, 5.1 R-L2).
///
/// Rules:
/// 1. Extracts the substring from the first `{` to the last `}` (tolerating Markdown fences or
///    surrounding text when JSON mode is unavailable).
/// 2. Requires a JSON object with `decisions` (array of strings), `actions` (array of objects
///    with string `task` and optional string-or-null `owner` and `due`), and `questions` (array
///    of strings). Any field type mismatch returns `Err(LlmError::BadResponse)`.
/// 3. Trims leading/trailing whitespace on all strings and drops empty items (empty strings in
///    `decisions`/`questions`, actions with an empty `task`, and empty `owner`/`due` become `None`).
pub fn parse_brief(raw: &str) -> Result<BriefOutput, LlmError> {
    let trimmed = raw.trim();
    let Some(start) = trimmed.find('{') else {
        return Err(LlmError::BadResponse(
            "brief response missing JSON object".to_string(),
        ));
    };
    let Some(end) = trimmed.rfind('}') else {
        return Err(LlmError::BadResponse(
            "brief response missing closing brace".to_string(),
        ));
    };
    if start >= end {
        return Err(LlmError::BadResponse(
            "brief response has malformed JSON braces".to_string(),
        ));
    }

    let slice = &trimmed[start..=end];
    let root: Value = serde_json::from_str(slice)
        .map_err(|_| LlmError::BadResponse("invalid brief JSON syntax".to_string()))?;
    let Some(obj) = root.as_object() else {
        return Err(LlmError::BadResponse(
            "brief JSON root must be an object".to_string(),
        ));
    };

    let decisions = parse_string_list(obj, "decisions")?;
    let actions = parse_action_list(obj)?;
    let questions = parse_string_list(obj, "questions")?;

    Ok(BriefOutput {
        decisions,
        actions,
        questions,
    })
}

fn parse_string_list(
    obj: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<Vec<String>, LlmError> {
    let Some(val) = obj.get(field) else {
        return Err(LlmError::BadResponse(format!(
            "brief JSON missing '{field}' array"
        )));
    };
    let Some(arr) = val.as_array() else {
        return Err(LlmError::BadResponse(format!(
            "brief JSON '{field}' must be an array"
        )));
    };

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return Err(LlmError::BadResponse(format!(
                "brief JSON '{field}' items must be strings"
            )));
        };
        let cleaned = s.trim();
        if !cleaned.is_empty() {
            out.push(cleaned.to_string());
        }
    }
    Ok(out)
}

fn parse_optional_string_field(
    obj: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<String>, LlmError> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let cleaned = s.trim();
            if cleaned.is_empty() {
                Ok(None)
            } else {
                Ok(Some(cleaned.to_string()))
            }
        }
        Some(_) => Err(LlmError::BadResponse(format!(
            "brief JSON action '{field}' must be a string or null"
        ))),
    }
}

fn parse_action_list(obj: &serde_json::Map<String, Value>) -> Result<Vec<ActionItem>, LlmError> {
    let Some(val) = obj.get("actions") else {
        return Err(LlmError::BadResponse(
            "brief JSON missing 'actions' array".to_string(),
        ));
    };
    let Some(arr) = val.as_array() else {
        return Err(LlmError::BadResponse(
            "brief JSON 'actions' must be an array".to_string(),
        ));
    };

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(action_obj) = item.as_object() else {
            return Err(LlmError::BadResponse(
                "brief JSON action entry must be an object".to_string(),
            ));
        };
        let Some(task_val) = action_obj.get("task") else {
            return Err(LlmError::BadResponse(
                "brief JSON action missing 'task' string".to_string(),
            ));
        };
        let Some(task_str) = task_val.as_str() else {
            return Err(LlmError::BadResponse(
                "brief JSON action 'task' must be a string".to_string(),
            ));
        };
        let owner = parse_optional_string_field(action_obj, "owner")?;
        let due = parse_optional_string_field(action_obj, "due")?;
        let cleaned_task = task_str.trim();
        if !cleaned_task.is_empty() {
            out.push(ActionItem {
                task: cleaned_task.to_string(),
                owner,
                due,
            });
        }
    }
    Ok(out)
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
    fn l_t4_parse_reply_glossed_valid_eight_lines() {
        let raw = "\
▶ Are we queuing another match right now?
우리 지금 한 판 더 돌리는 거야?
Yeah, I'm down for one more.
응, 나 한 판 더 할래.
Give me two minutes to grab water.
물 좀 떠 오게 2분만 줘.
I gotta head out after this one.
난 이번 판 끝나고 가야 해.";

        let parsed = parse_reply(raw, true).expect("valid 8-line reply");
        assert_eq!(
            parsed.target_text,
            "Are we queuing another match right now?"
        );
        assert_eq!(
            parsed.target_gloss.as_deref(),
            Some("우리 지금 한 판 더 돌리는 거야?")
        );
        assert_eq!(
            parsed.replies,
            vec![
                ReplyPair {
                    text: "Yeah, I'm down for one more.".to_string(),
                    gloss: Some("응, 나 한 판 더 할래.".to_string()),
                },
                ReplyPair {
                    text: "Give me two minutes to grab water.".to_string(),
                    gloss: Some("물 좀 떠 오게 2분만 줘.".to_string()),
                },
                ReplyPair {
                    text: "I gotta head out after this one.".to_string(),
                    gloss: Some("난 이번 판 끝나고 가야 해.".to_string()),
                },
            ]
        );
    }

    #[test]
    fn l_t4_parse_reply_glossed_strips_mixed_labels_and_blank_lines() {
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

        let parsed = parse_reply(raw, true).expect("labeled reply");
        assert_eq!(parsed.target_text, "Did you see that clutch play?");
        assert_eq!(
            parsed.target_gloss.as_deref(),
            Some("방금 그 클러치 플레이 봤어?")
        );
        assert_eq!(parsed.replies.len(), 3);
        assert_eq!(parsed.replies[0].text, "That was insane!");
        assert_eq!(parsed.replies[0].gloss.as_deref(), Some("진짜 미쳤더라!"));
        assert_eq!(parsed.replies[1].text, "No way you pulled that off.");
        assert_eq!(
            parsed.replies[1].gloss.as_deref(),
            Some("그걸 해내다니 말이 안 돼.")
        );
        assert_eq!(parsed.replies[2].text, "Clip that immediately.");
        assert_eq!(parsed.replies[2].gloss.as_deref(), Some("당장 클립 따 놔."));
    }

    #[test]
    fn l_t4_parse_reply_glossed_rejects_too_few_lines_and_single_notice() {
        // Single Korean fallback line
        assert_eq!(parse_reply("알아들을 수 있는 내용이 없어.", true), None);

        // Only target_text + target_gloss (0 pairs)
        assert_eq!(parse_reply("▶ Hello there.\n안녕.", true), None);

        // 3 lines (incomplete first pair -> 0 pairs)
        assert_eq!(parse_reply("▶ Hello there.\n안녕.\nHey!", true), None);

        // Empty input
        assert_eq!(parse_reply("   \n\n  ", true), None);
    }

    #[test]
    fn l_t4_parse_reply_glossed_accepts_one_or_two_pairs_and_ignores_trailing_odd_line() {
        let raw = "\
▶ Ready?
준비됐어?
Always ready.
언제든 준비됐지.
Stray trailing line";

        let parsed = parse_reply(raw, true).expect("one complete pair");
        assert_eq!(parsed.target_text, "Ready?");
        assert_eq!(parsed.target_gloss.as_deref(), Some("준비됐어?"));
        assert_eq!(parsed.replies.len(), 1);
        assert_eq!(parsed.replies[0].text, "Always ready.");
        assert_eq!(parsed.replies[0].gloss.as_deref(), Some("언제든 준비됐지."));
    }

    #[test]
    fn l_t4_parse_reply_unglossed_valid_four_lines() {
        let raw = "\
▶ 오늘 한 판만 더 돌리고 잘래?
응, 딱 한 판만 더 하자.
난 이제 너무 졸려서 먼저 잘게.
물 좀 떠 올게, 2분만 기다려 줘.";

        let parsed = parse_reply(raw, false).expect("valid 4-line unglossed reply");
        assert_eq!(parsed.target_text, "오늘 한 판만 더 돌리고 잘래?");
        assert_eq!(parsed.target_gloss, None);
        assert_eq!(
            parsed.replies,
            vec![
                ReplyPair {
                    text: "응, 딱 한 판만 더 하자.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "난 이제 너무 졸려서 먼저 잘게.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "물 좀 떠 올게, 2분만 기다려 줘.".to_string(),
                    gloss: None,
                },
            ]
        );
    }

    #[test]
    fn l_t4_parse_reply_unglossed_strips_mixed_labels_and_blank_lines() {
        let raw = "\
Line 1: ▶ 방금 그 장면 봤어?

Reply 1: 완전 대박이더라!
option 2 - 다시 돌려 보고 싶다.

REPLY 3) 나도 방금 소리 질렀어.
";

        let parsed = parse_reply(raw, false).expect("labeled unglossed reply");
        assert_eq!(parsed.target_text, "방금 그 장면 봤어?");
        assert_eq!(parsed.target_gloss, None);
        assert_eq!(
            parsed.replies,
            vec![
                ReplyPair {
                    text: "완전 대박이더라!".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "다시 돌려 보고 싶다.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "나도 방금 소리 질렀어.".to_string(),
                    gloss: None,
                },
            ]
        );
    }

    #[test]
    fn l_t4_parse_reply_unglossed_rejects_too_few_lines() {
        // Single fallback line (no replies)
        assert_eq!(parse_reply("알아들을 수 있는 내용이 없어.", false), None);

        // Only target line (0 replies)
        assert_eq!(parse_reply("▶ 안녕?", false), None);

        // Marker-only target line
        assert_eq!(parse_reply("▶\n응 안녕", false), None);

        // Empty input
        assert_eq!(parse_reply("   \n\n  ", false), None);
    }
}

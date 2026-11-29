//! Dynamic system prompt builders for translation and reply suggestions (`lang-plan` 4.2 L-1, L-2, L-4).

use rtt_core::Lang;

/// System prompt template for incremental live key points (`prompts/keynotes_system.txt`, N-L1).
pub const KEYNOTES_SYSTEM_TEMPLATE: &str = include_str!("../prompts/keynotes_system.txt");

/// System prompt template for one-page Markdown summaries (`prompts/summary_system.txt`, N-L1).
pub const SUMMARY_SYSTEM_TEMPLATE: &str = include_str!("../prompts/summary_system.txt");

/// System prompt template for structured JSON meeting briefs (`prompts/brief_system.txt`, R-L1).
pub const BRIEF_SYSTEM_TEMPLATE: &str = include_str!("../prompts/brief_system.txt");

/// System prompt template for translating what the user wants to say (`prompts/compose_system.txt`, C-2).
pub const COMPOSE_SYSTEM_TEMPLATE: &str = include_str!("../prompts/compose_system.txt");

/// Builds the Say compose system prompt for `(source, target)` (`say-plan` 3.3, C-2).
#[must_use]
pub fn compose_system_prompt(source: Lang, target: Lang) -> String {
    let style_hint = target
        .style_hint()
        .map_or_else(String::new, |hint| format!(" {hint}"));
    COMPOSE_SYSTEM_TEMPLATE
        .trim_end()
        .replace("{source}", source.english_name())
        .replace("{target}", target.english_name())
        .replace("{style_hint}", &style_hint)
}

/// Builds the live keynotes system prompt for `target` language (`notes-plan` N-L2).
#[must_use]
pub fn keynotes_system_prompt(target: Lang) -> String {
    KEYNOTES_SYSTEM_TEMPLATE.replace("{target}", target.english_name())
}

/// Builds the meeting summary system prompt for `target` language (`notes-plan` N-L3).
#[must_use]
pub fn summary_system_prompt(target: Lang) -> String {
    SUMMARY_SYSTEM_TEMPLATE.replace("{target}", target.english_name())
}

/// Builds the meeting brief system prompt for `target` language (`review-plan` 4.5, R-L1).
#[must_use]
pub fn brief_system_prompt(target: Lang) -> String {
    BRIEF_SYSTEM_TEMPLATE.replace("{target}", target.english_name())
}

/// Builds the translation system prompt for `(source, target)` (`lang-plan` 4.2 L-1).
#[must_use]
pub fn translate_system_prompt(source: Option<Lang>, target: Lang) -> String {
    let mut prompt = String::from(
        "You are a simultaneous interpreter for a casual voice chat between streamers and friends (games, tech, YouTube, everyday talk).",
    );
    if let Some(src) = source {
        prompt.push_str(" The speech is in ");
        prompt.push_str(src.english_name());
        prompt.push('.');
    }
    prompt.push_str(" Translate the sentence enclosed in 🔤 into natural spoken ");
    prompt.push_str(target.english_name());
    prompt.push_str(
        " within a single line. The input is live speech-to-text, so it may be cut off or contain recognition errors: translate what is there, do not complete or explain it.",
    );
    if let Some(hint) = target.style_hint() {
        prompt.push(' ');
        prompt.push_str(hint);
    }
    prompt.push_str(
        " Keep product names, game titles and technical terms in their original form. Output only the translation and REMOVE all 🔤.",
    );
    prompt
}

/// Builds the reply-suggestion system prompt for `(conversation, gloss)` (`lang-plan` 4.2 L-2).
///
/// When `conversation == Some(gloss)`, renders the 4-line format without glosses; otherwise
/// renders the 8-line format with translations in `gloss`.
#[must_use]
pub fn reply_system_prompt(conversation: Option<Lang>, gloss: Lang) -> String {
    let gloss_name = gloss.english_name();
    let conv_name = conversation.map_or("the language of the transcript", Lang::english_name);
    let glossed = conversation != Some(gloss);

    let mut prompt = format!("You help a {gloss_name} speaker join a casual voice chat");
    if let Some(conv) = conversation {
        prompt.push_str(" held in ");
        prompt.push_str(conv.english_name());
    }
    prompt.push_str(
        " on Discord (streamers and friends talking). You receive the most recent transcript lines, oldest first. They come from live speech-to-text, so lines may be cut off, overlap each other or contain recognition errors.\n",
    );
    prompt.push_str(
        "Find the LAST SENTENCE that was said: the final complete thought in the transcript. If the final line is only a short cut-off fragment, use the last complete sentence instead, merged with the fragment when the fragment continues it. Write replies to that sentence only. Use earlier lines only to understand what it means. Do not reply to older topics.\n",
    );

    if glossed {
        prompt
            .push_str("Output exactly these 8 lines and nothing else, following this template:\n");
        prompt.push_str(&format!(
            "▶ <the last sentence in {conv_name}, lightly cleaned up>\n"
        ));
        prompt.push_str(&format!("<its {gloss_name} translation>\n"));
        prompt.push_str(&format!(
            "<reply 1: a natural, casual sentence in {conv_name} I could say right now>\n"
        ));
        prompt.push_str(&format!("<{gloss_name} translation of reply 1>\n"));
        prompt.push_str(&format!("<reply 2 in {conv_name}>\n"));
        prompt.push_str(&format!("<{gloss_name} translation of reply 2>\n"));
        prompt.push_str(&format!("<reply 3 in {conv_name}>\n"));
        prompt.push_str(&format!("<{gloss_name} translation of reply 3>\n"));
        if let Some(hint) = gloss.style_hint() {
            prompt.push_str(&format!("For the {gloss_name} translations: {hint} "));
        }
    } else {
        prompt
            .push_str("Output exactly these 4 lines and nothing else, following this template:\n");
        prompt.push_str(&format!(
            "▶ <the last sentence in {conv_name}, lightly cleaned up>\n"
        ));
        prompt.push_str(&format!(
            "<reply 1: a natural, casual sentence in {conv_name} I could say right now>\n"
        ));
        prompt.push_str(&format!("<reply 2 in {conv_name}>\n"));
        prompt.push_str(&format!("<reply 3 in {conv_name}>\n"));
        if let Some(hint) = gloss.style_hint() {
            prompt.push_str(hint);
            prompt.push(' ');
        }
    }

    prompt.push_str(&format!(
        "Always give 3 different replies. Never write labels such as 'Line 1:' or 'Reply 1:', numbering, headings or intro text. Never invent facts that are not in the transcript. If nothing intelligible was said, say so in one {gloss_name} line instead."
    ));
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_t1_en_to_ko_translate_prompt_retains_all_original_instructions() {
        let prompt = translate_system_prompt(Some(Lang::En), Lang::Ko);

        // Single line
        assert!(prompt.contains("within a single line"));
        // Cut-off / STT errors without completing or explaining
        assert!(prompt.contains("may be cut off or contain recognition errors"));
        assert!(prompt.contains("translate what is there, do not complete or explain it"));
        // Proper nouns / technical terms kept in original form
        assert!(prompt.contains(
            "Keep product names, game titles and technical terms in their original form."
        ));
        // Korean casual register
        assert!(prompt.contains("Use casual 반말 consistently."));
        // Marker removal & translation-only output
        assert!(prompt.contains("Output only the translation and REMOVE all 🔤."));
        // Source & target language
        assert!(prompt.contains("casual voice chat"));
        assert!(prompt.contains("The speech is in English."));
        assert!(prompt.contains("into natural spoken Korean"));
    }

    #[test]
    fn l_t2_translate_prompt_handles_ja_ko_none_source_and_non_korean_target() {
        let ja_ko = translate_system_prompt(Some(Lang::Ja), Lang::Ko);
        assert!(ja_ko.contains("The speech is in Japanese."));
        assert!(ja_ko.contains("into natural spoken Korean"));
        assert!(ja_ko.contains("Use casual 반말 consistently."));

        let unknown_ko = translate_system_prompt(None, Lang::Ko);
        assert!(!unknown_ko.contains("The speech is in "));
        assert!(!unknown_ko.contains("English"));
        assert!(unknown_ko.contains("into natural spoken Korean"));
        assert!(unknown_ko.contains("Use casual 반말 consistently."));

        let ko_en = translate_system_prompt(Some(Lang::Ko), Lang::En);
        assert!(ko_en.contains("The speech is in Korean."));
        assert!(ko_en.contains("into natural spoken English"));
        assert!(!ko_en.contains("반말"));
    }

    #[test]
    fn l_t3_reply_prompt_supports_glossed_unglossed_and_unknown_conversation() {
        // en / ko -> 8-line format with Korean glosses and 반말 hint
        let en_ko = reply_system_prompt(Some(Lang::En), Lang::Ko);
        assert!(
            en_ko.starts_with("You help a Korean speaker join a casual voice chat held in English")
        );
        assert!(en_ko.contains("Output exactly these 8 lines"));
        assert!(en_ko.contains("Korean translation"));
        assert!(en_ko.contains("Use casual 반말 consistently."));
        assert!(en_ko.contains("say so in one Korean line instead."));
        assert!(en_ko.contains("Always give 3 different replies."));
        assert!(en_ko.contains("Never write labels such as 'Line 1:' or 'Reply 1:'"));
        assert!(en_ko.contains("Never invent facts that are not in the transcript."));

        // ko / ko -> 4-line format without glosses, fallback line in Korean
        let ko_ko = reply_system_prompt(Some(Lang::Ko), Lang::Ko);
        assert!(
            ko_ko.starts_with("You help a Korean speaker join a casual voice chat held in Korean")
        );
        assert!(ko_ko.contains("Output exactly these 4 lines"));
        assert!(!ko_ko.contains("Output exactly these 8 lines"));
        assert!(!ko_ko.contains("Korean translation"));
        assert!(ko_ko.contains("say so in one Korean line instead."));

        // en / ja -> 8-line format, fallback line in Japanese, no 반말
        let en_ja = reply_system_prompt(Some(Lang::En), Lang::Ja);
        assert!(en_ja
            .starts_with("You help a Japanese speaker join a casual voice chat held in English"));
        assert!(en_ja.contains("Output exactly these 8 lines"));
        assert!(en_ja.contains("Japanese translation"));
        assert!(!en_ja.contains("반말"));
        assert!(en_ja.contains("say so in one Japanese line instead."));

        // None / en -> "the language of the transcript" and no "held in", fallback in English
        let auto_en = reply_system_prompt(None, Lang::En);
        assert!(
            auto_en.starts_with("You help a English speaker join a casual voice chat on Discord")
        );
        assert!(!auto_en.contains("held in "));
        assert!(auto_en.contains("the language of the transcript"));
        assert!(auto_en.contains("Output exactly these 8 lines"));
        assert!(auto_en.contains("say so in one English line instead."));
    }
}

//! Same-language translation decisions for streaming transcripts (M4 A3).

use std::ops::RangeInclusive;

use rtt_core::Lang;

const HANGUL: RangeInclusive<char> = '\u{AC00}'..='\u{D7A3}';
const KANA: RangeInclusive<char> = '\u{3040}'..='\u{30FF}';
const HAN: RangeInclusive<char> = '\u{4E00}'..='\u{9FFF}';
const CYRILLIC: RangeInclusive<char> = '\u{0400}'..='\u{04FF}';

fn has_two(text: &str, script: RangeInclusive<char>) -> bool {
    text.chars().filter(|c| script.contains(c)).nth(1).is_some()
}

fn has_long_latin_run(text: &str) -> bool {
    let mut run = 0;
    for word in text.split_whitespace() {
        if word.bytes().any(|b| b.is_ascii_alphabetic())
            && !word.chars().any(|c| {
                HANGUL.contains(&c)
                    || KANA.contains(&c)
                    || HAN.contains(&c)
                    || CYRILLIC.contains(&c)
            })
        {
            run += 1;
            if run == 8 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Returns whether the transcript can be shown as-is for the selected target language.
#[must_use]
pub fn should_skip_same_language(text: &str, detected_lang: Option<&str>, target: Lang) -> bool {
    let detected = detected_lang
        .and_then(|code| code.get(..2))
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&target.code()[..2]));
    let matches = match target {
        Lang::Ko => detected || has_two(text, HANGUL),
        Lang::Ja => detected || has_two(text, KANA),
        Lang::ZhHans | Lang::ZhHant => {
            detected || (has_two(text, HAN) && !has_two(text, HANGUL) && !has_two(text, KANA))
        }
        Lang::Ru => detected || has_two(text, CYRILLIC),
        _ => return detected,
    };
    matches && !has_long_latin_run(text)
}

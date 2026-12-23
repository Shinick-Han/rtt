//! Language and Live Captions locale contracts (`lang-plan` section 3.1).

use serde::{Deserialize, Serialize};

/// Translation, reply, and heard-language code supported by RTT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    /// English (`en`).
    #[serde(rename = "en")]
    En,
    /// Korean (`ko`).
    #[serde(rename = "ko")]
    Ko,
    /// Japanese (`ja`).
    #[serde(rename = "ja")]
    Ja,
    /// Simplified Chinese (`zh-Hans`).
    #[serde(rename = "zh-Hans")]
    ZhHans,
    /// Traditional Chinese (`zh-Hant`).
    #[serde(rename = "zh-Hant")]
    ZhHant,
    /// French (`fr`).
    #[serde(rename = "fr")]
    Fr,
    /// German (`de`).
    #[serde(rename = "de")]
    De,
    /// Spanish (`es`).
    #[serde(rename = "es")]
    Es,
    /// Portuguese (`pt`).
    #[serde(rename = "pt")]
    Pt,
    /// Italian (`it`).
    #[serde(rename = "it")]
    It,
    /// Danish (`da`).
    #[serde(rename = "da")]
    Da,
    /// Vietnamese (`vi`).
    #[serde(rename = "vi")]
    Vi,
    /// Indonesian (`id`).
    #[serde(rename = "id")]
    Id,
    /// Russian (`ru`).
    #[serde(rename = "ru")]
    Ru,
}

impl Lang {
    /// All supported languages in canonical UI display order.
    pub const ALL: [Lang; 14] = [
        Self::En,
        Self::Ko,
        Self::Ja,
        Self::ZhHans,
        Self::ZhHant,
        Self::Fr,
        Self::De,
        Self::Es,
        Self::Pt,
        Self::It,
        Self::Da,
        Self::Vi,
        Self::Id,
        Self::Ru,
    ];

    /// Canonical BCP-47 language code matching the serialized serde representation.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
            Self::Ja => "ja",
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Es => "es",
            Self::Pt => "pt",
            Self::It => "it",
            Self::Da => "da",
            Self::Vi => "vi",
            Self::Id => "id",
            Self::Ru => "ru",
        }
    }

    /// Language code sent to Soniox, which uses one `"zh"` code for both Chinese scripts.
    #[must_use]
    pub const fn soniox_code(self) -> &'static str {
        match self {
            Self::ZhHans | Self::ZhHant => "zh",
            _ => self.code(),
        }
    }

    /// Parses a language code case-insensitively, treating `'_'` as `'-'`.
    #[must_use]
    pub fn from_code(s: &str) -> Option<Lang> {
        let normalized = s.replace('_', "-");
        Self::ALL
            .into_iter()
            .find(|lang| lang.code().eq_ignore_ascii_case(&normalized))
    }

    /// English language name used in LLM system prompts.
    #[must_use]
    pub const fn english_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ko => "Korean",
            Self::Ja => "Japanese",
            Self::ZhHans => "Simplified Chinese",
            Self::ZhHant => "Traditional Chinese",
            Self::Fr => "French",
            Self::De => "German",
            Self::Es => "Spanish",
            Self::Pt => "Portuguese",
            Self::It => "Italian",
            Self::Da => "Danish",
            Self::Vi => "Vietnamese",
            Self::Id => "Indonesian",
            Self::Ru => "Russian",
        }
    }

    /// English label displayed in the terminal UI.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ko => "Korean",
            Self::Ja => "Japanese",
            Self::ZhHans => "Chinese (Simplified)",
            Self::ZhHant => "Chinese (Traditional)",
            Self::Fr => "French",
            Self::De => "German",
            Self::Es => "Spanish",
            Self::Pt => "Portuguese",
            Self::It => "Italian",
            Self::Da => "Danish",
            Self::Vi => "Vietnamese",
            Self::Id => "Indonesian",
            Self::Ru => "Russian",
        }
    }

    /// Optional translation and gloss register/style instruction appended to LLM prompts.
    #[must_use]
    pub const fn style_hint(self) -> Option<&'static str> {
        match self {
            Self::Ko => Some("Use casual 반말 consistently."), // hangul-ok: Korean register prompt hint (B-1)
            _ => None,
        }
    }

    /// Returns `true` for scripts with high information density per character (CJK / Hangul).
    #[must_use]
    pub const fn dense(self) -> bool {
        matches!(self, Self::Ko | Self::Ja | Self::ZhHans | Self::ZhHant)
    }
}

/// Speech recognition locale supported by Windows Live Captions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CaptionLocale {
    /// English (United States), `en-US`.
    #[serde(rename = "en-US")]
    EnUs,
    /// English (United Kingdom), `en-GB`.
    #[serde(rename = "en-GB")]
    EnGb,
    /// English (Australia), `en-AU`.
    #[serde(rename = "en-AU")]
    EnAu,
    /// English (Canada), `en-CA`.
    #[serde(rename = "en-CA")]
    EnCa,
    /// English (India), `en-IN`.
    #[serde(rename = "en-IN")]
    EnIn,
    /// English (Ireland), `en-IE`.
    #[serde(rename = "en-IE")]
    EnIe,
    /// English (New Zealand), `en-NZ`.
    #[serde(rename = "en-NZ")]
    EnNz,
    /// Simplified Chinese (China), `zh-CN`.
    #[serde(rename = "zh-CN")]
    ZhCn,
    /// Traditional Chinese (Hong Kong), `zh-HK`.
    #[serde(rename = "zh-HK")]
    ZhHk,
    /// Traditional Chinese (Taiwan), `zh-TW`.
    #[serde(rename = "zh-TW")]
    ZhTw,
    /// French (France), `fr-FR`.
    #[serde(rename = "fr-FR")]
    FrFr,
    /// French (Canada), `fr-CA`.
    #[serde(rename = "fr-CA")]
    FrCa,
    /// Portuguese (Brazil), `pt-BR`.
    #[serde(rename = "pt-BR")]
    PtBr,
    /// Portuguese (Portugal), `pt-PT`.
    #[serde(rename = "pt-PT")]
    PtPt,
    /// Spanish (Spain), `es-ES`.
    #[serde(rename = "es-ES")]
    EsEs,
    /// Spanish (Mexico), `es-MX`.
    #[serde(rename = "es-MX")]
    EsMx,
    /// Korean (Korea), `ko-KR`.
    #[serde(rename = "ko-KR")]
    KoKr,
    /// Japanese (Japan), `ja-JP`.
    #[serde(rename = "ja-JP")]
    JaJp,
    /// German (Germany), `de-DE`.
    #[serde(rename = "de-DE")]
    DeDe,
    /// Italian (Italy), `it-IT`.
    #[serde(rename = "it-IT")]
    ItIt,
    /// Danish (Denmark), `da-DK`.
    #[serde(rename = "da-DK")]
    DaDk,
}

impl CaptionLocale {
    /// All 21 Live Captions locales in canonical display order.
    pub const ALL: [CaptionLocale; 21] = [
        Self::EnUs,
        Self::EnGb,
        Self::EnAu,
        Self::EnCa,
        Self::EnIn,
        Self::EnIe,
        Self::EnNz,
        Self::ZhCn,
        Self::ZhHk,
        Self::ZhTw,
        Self::FrFr,
        Self::FrCa,
        Self::PtBr,
        Self::PtPt,
        Self::EsEs,
        Self::EsMx,
        Self::KoKr,
        Self::JaJp,
        Self::DeDe,
        Self::ItIt,
        Self::DaDk,
    ];

    /// Windows Live Captions registry tag (`CaptionLanguage`), matching the serde value.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::EnGb => "en-GB",
            Self::EnAu => "en-AU",
            Self::EnCa => "en-CA",
            Self::EnIn => "en-IN",
            Self::EnIe => "en-IE",
            Self::EnNz => "en-NZ",
            Self::ZhCn => "zh-CN",
            Self::ZhHk => "zh-HK",
            Self::ZhTw => "zh-TW",
            Self::FrFr => "fr-FR",
            Self::FrCa => "fr-CA",
            Self::PtBr => "pt-BR",
            Self::PtPt => "pt-PT",
            Self::EsEs => "es-ES",
            Self::EsMx => "es-MX",
            Self::KoKr => "ko-KR",
            Self::JaJp => "ja-JP",
            Self::DeDe => "de-DE",
            Self::ItIt => "it-IT",
            Self::DaDk => "da-DK",
        }
    }

    /// Parses a locale tag case-insensitively.
    #[must_use]
    pub fn from_tag(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|loc| loc.tag().eq_ignore_ascii_case(s))
    }

    /// Maps this recognition locale to its corresponding [`Lang`].
    #[must_use]
    pub const fn lang(self) -> Lang {
        match self {
            Self::EnUs
            | Self::EnGb
            | Self::EnAu
            | Self::EnCa
            | Self::EnIn
            | Self::EnIe
            | Self::EnNz => Lang::En,
            Self::ZhCn => Lang::ZhHans,
            Self::ZhHk | Self::ZhTw => Lang::ZhHant,
            Self::FrFr | Self::FrCa => Lang::Fr,
            Self::PtBr | Self::PtPt => Lang::Pt,
            Self::EsEs | Self::EsMx => Lang::Es,
            Self::KoKr => Lang::Ko,
            Self::JaJp => Lang::Ja,
            Self::DeDe => Lang::De,
            Self::ItIt => Lang::It,
            Self::DaDk => Lang::Da,
        }
    }

    /// English label displayed in the terminal UI.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EnUs => "English (US)",
            Self::EnGb => "English (UK)",
            Self::EnAu => "English (Australia)",
            Self::EnCa => "English (Canada)",
            Self::EnIn => "English (India)",
            Self::EnIe => "English (Ireland)",
            Self::EnNz => "English (New Zealand)",
            Self::ZhCn => "Chinese (Simplified)",
            Self::ZhHk => "Chinese (Hong Kong)",
            Self::ZhTw => "Chinese (Taiwan)",
            Self::FrFr => "French (France)",
            Self::FrCa => "French (Canada)",
            Self::PtBr => "Portuguese (Brazil)",
            Self::PtPt => "Portuguese (Portugal)",
            Self::EsEs => "Spanish (Spain)",
            Self::EsMx => "Spanish (Mexico)",
            Self::KoKr => "Korean",
            Self::JaJp => "Japanese",
            Self::DeDe => "German",
            Self::ItIt => "Italian",
            Self::DaDk => "Danish",
        }
    }
}

/// Languages the pipeline uses when it builds a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageSettings {
    /// Language Live Captions is recognizing now; `None` while unknown or changing.
    pub heard: Option<Lang>,
    /// Translation and reply-gloss language.
    pub target: Lang,
}

impl LanguageSettings {
    /// Returns `true` when `heard == Some(target)`.
    #[must_use]
    pub fn same_language(&self) -> bool {
        self.heard == Some(self.target)
    }
}

impl Default for LanguageSettings {
    fn default() -> Self {
        Self {
            heard: Some(Lang::En),
            target: Lang::Ko,
        }
    }
}

/// Read side of the current language settings. Callable from any thread; never blocks long.
pub trait LanguageView: Send + Sync {
    /// Returns the currently active language settings.
    fn current(&self) -> LanguageSettings;
}

/// A fixed [`LanguageView`] for tests and defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FixedLanguages(pub LanguageSettings);

impl LanguageView for FixedLanguages {
    fn current(&self) -> LanguageSettings {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k1_lang_and_caption_locale_roundtrip_and_invariants() {
        assert_eq!(Lang::ALL.len(), 14);
        assert_eq!(CaptionLocale::ALL.len(), 21);

        for lang in Lang::ALL {
            let code = lang.code();
            assert_eq!(Lang::from_code(code), Some(lang));
            assert_eq!(Lang::from_code(&code.to_ascii_uppercase()), Some(lang));

            let json = serde_json::to_string(&lang).unwrap();
            assert_eq!(json, format!("\"{code}\""));
            assert_eq!(serde_json::from_str::<Lang>(&json).unwrap(), lang);

            let soniox = match lang {
                Lang::ZhHans | Lang::ZhHant => "zh",
                _ => code,
            };
            assert_eq!(lang.soniox_code(), soniox);

            assert!(!lang.english_name().is_empty());
            assert!(!lang.label().is_empty());
        }

        assert_eq!(Lang::from_code("ZH_hans"), Some(Lang::ZhHans));
        assert_eq!(Lang::from_code("zh_HANT"), Some(Lang::ZhHant));
        assert_eq!(Lang::from_code("unknown"), None);
        assert_eq!(Lang::Ko.style_hint(), Some("Use casual 반말 consistently."));
        assert_eq!(Lang::En.style_hint(), None);
        assert!(Lang::Ko.dense());
        assert!(Lang::Ja.dense());
        assert!(Lang::ZhHans.dense());
        assert!(Lang::ZhHant.dense());
        assert!(!Lang::En.dense());

        for loc in CaptionLocale::ALL {
            let tag = loc.tag();
            assert_eq!(CaptionLocale::from_tag(tag), Some(loc));
            assert_eq!(
                CaptionLocale::from_tag(&tag.to_ascii_lowercase()),
                Some(loc)
            );

            let json = serde_json::to_string(&loc).unwrap();
            assert_eq!(json, format!("\"{tag}\""));
            assert_eq!(serde_json::from_str::<CaptionLocale>(&json).unwrap(), loc);

            assert!(Lang::ALL.contains(&loc.lang()));
            assert!(!loc.label().is_empty());
        }

        assert_eq!(CaptionLocale::from_tag("xx-YY"), None);

        let default_settings = LanguageSettings::default();
        assert_eq!(default_settings.heard, Some(Lang::En));
        assert_eq!(default_settings.target, Lang::Ko);
        assert!(!default_settings.same_language());
        assert!(LanguageSettings {
            heard: Some(Lang::Ko),
            target: Lang::Ko,
        }
        .same_language());
        assert!(!LanguageSettings {
            heard: None,
            target: Lang::Ko,
        }
        .same_language());

        let view: Box<dyn LanguageView> = Box::new(FixedLanguages(default_settings));
        assert_eq!(view.current(), default_settings);
    }
}

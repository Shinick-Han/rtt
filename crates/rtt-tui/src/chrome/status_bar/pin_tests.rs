use ratatui::crossterm::event::KeyCode;
use rtt_core::{CaptionLocale, Lang};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};

use super::build_mode_with_lang_spans;
use crate::hit::HitTarget;
use crate::state::DisplayMode;
use crate::theme::Theme;

const THEMES: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::Plain];
const TARGETS: [Lang; 2] = [Lang::Ko, Lang::En];

fn hit_pairs() -> [(Option<HitTarget>, Option<HitTarget>); 2] {
    [
        (
            Some(HitTarget::Key(KeyCode::F(3))),
            Some(HitTarget::Key(KeyCode::F(10))),
        ),
        (None, None),
    ]
}

fn status_with(caption: CaptionLocaleState, target: Lang) -> LanguageStatus {
    LanguageStatus {
        caption,
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target,
    }
}

#[test]
fn b_p1_unknown_and_record_only_return_none() {
    let all_modes = [
        DisplayMode::Translate,
        DisplayMode::Transcribe,
        DisplayMode::RecordOnly,
    ];
    let non_unknown_states = [
        CaptionLocaleState::Set(CaptionLocale::EnUs),
        CaptionLocaleState::Applying {
            to: CaptionLocale::EnUs,
        },
        CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::EnUs,
        },
        CaptionLocaleState::Failed {
            to: CaptionLocale::EnUs,
            reason: "registry denied".to_string(),
        },
    ];

    for theme in THEMES {
        for target in TARGETS {
            for (mode_hit, lang_hit) in hit_pairs() {
                let unknown = status_with(CaptionLocaleState::Unknown, target);
                for mode in all_modes {
                    assert_eq!(
                        build_mode_with_lang_spans(
                            mode, &unknown, false, theme, mode_hit, lang_hit
                        ),
                        None
                    );
                }

                for caption in &non_unknown_states {
                    let languages = status_with(caption.clone(), target);
                    assert_eq!(
                        build_mode_with_lang_spans(
                            DisplayMode::RecordOnly,
                            &languages,
                            false,
                            theme,
                            mode_hit,
                            lang_hit,
                        ),
                        None
                    );
                }
            }
        }
    }
}

#[test]
fn b_p1_set_translate_and_transcribe_spans_and_widths() {
    for theme in THEMES {
        let body = theme.body();
        let muted = theme.muted();
        for (mode_hit, lang_hit) in hit_pairs() {
            let diff = status_with(CaptionLocaleState::Set(CaptionLocale::EnUs), Lang::Ko);
            let same = status_with(CaptionLocaleState::Set(CaptionLocale::EnUs), Lang::En);

            assert_eq!(
                build_mode_with_lang_spans(
                    DisplayMode::Translate,
                    &diff,
                    false,
                    theme,
                    mode_hit,
                    lang_hit
                ),
                Some((
                    vec![
                        ("Translate".to_string(), body, mode_hit),
                        (" ".to_string(), body, None),
                        ("English→Korean".to_string(), body, lang_hit),
                    ],
                    24,
                ))
            );
            assert_eq!(
                build_mode_with_lang_spans(
                    DisplayMode::Translate,
                    &same,
                    false,
                    theme,
                    mode_hit,
                    lang_hit
                ),
                Some((
                    vec![
                        ("Translate".to_string(), muted, mode_hit),
                        (" ".to_string(), muted, None),
                        ("English→English".to_string(), muted, lang_hit),
                    ],
                    25,
                ))
            );

            for languages in [&diff, &same] {
                assert_eq!(
                    build_mode_with_lang_spans(
                        DisplayMode::Transcribe,
                        languages,
                        false,
                        theme,
                        mode_hit,
                        lang_hit,
                    ),
                    Some((
                        vec![
                            ("Transcribe".to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            ("English".to_string(), body, lang_hit),
                        ],
                        18,
                    ))
                );
            }
        }
    }
}

#[test]
fn b_p1_applying_translate_and_transcribe_spans_and_widths() {
    for theme in THEMES {
        let body = theme.body();
        let muted = theme.muted();
        for (mode_hit, lang_hit) in hit_pairs() {
            let diff = status_with(
                CaptionLocaleState::Applying {
                    to: CaptionLocale::EnUs,
                },
                Lang::Ko,
            );
            let same = status_with(
                CaptionLocaleState::Applying {
                    to: CaptionLocale::EnUs,
                },
                Lang::En,
            );

            assert_eq!(
                build_mode_with_lang_spans(
                    DisplayMode::Translate,
                    &diff,
                    false,
                    theme,
                    mode_hit,
                    lang_hit
                ),
                Some((
                    vec![
                        ("Translate".to_string(), body, mode_hit),
                        (" ".to_string(), body, None),
                        ("English…".to_string(), muted, lang_hit),
                        ("→Korean".to_string(), body, lang_hit),
                    ],
                    25,
                ))
            );
            assert_eq!(
                build_mode_with_lang_spans(
                    DisplayMode::Translate,
                    &same,
                    false,
                    theme,
                    mode_hit,
                    lang_hit
                ),
                Some((
                    vec![
                        ("Translate".to_string(), body, mode_hit),
                        (" ".to_string(), body, None),
                        ("English…".to_string(), muted, lang_hit),
                        ("→English".to_string(), body, lang_hit),
                    ],
                    26,
                ))
            );

            for languages in [&diff, &same] {
                assert_eq!(
                    build_mode_with_lang_spans(
                        DisplayMode::Transcribe,
                        languages,
                        false,
                        theme,
                        mode_hit,
                        lang_hit,
                    ),
                    Some((
                        vec![
                            ("Transcribe".to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            ("English…".to_string(), muted, lang_hit),
                        ],
                        19,
                    ))
                );
            }
        }
    }
}

#[test]
fn b_p1_needs_restart_and_failed_translate_and_transcribe_spans_and_widths() {
    for theme in THEMES {
        let body = theme.body();
        let muted = theme.muted();
        let danger = theme.danger();
        let cases = [
            (
                CaptionLocaleState::NeedsRestart {
                    to: CaptionLocale::EnUs,
                },
                "English (restart)",
                muted,
                34,
                35,
                28,
            ),
            (
                CaptionLocaleState::Failed {
                    to: CaptionLocale::EnUs,
                    reason: "registry denied".to_string(),
                },
                "English (failed)",
                danger,
                33,
                34,
                27,
            ),
        ];
        for (mode_hit, lang_hit) in hit_pairs() {
            for (caption, label, label_style, w_diff, w_same, w_transcribe) in &cases {
                let diff = status_with(caption.clone(), Lang::Ko);
                let same = status_with(caption.clone(), Lang::En);

                assert_eq!(
                    build_mode_with_lang_spans(
                        DisplayMode::Translate,
                        &diff,
                        false,
                        theme,
                        mode_hit,
                        lang_hit,
                    ),
                    Some((
                        vec![
                            ("Translate".to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            ((*label).to_string(), *label_style, lang_hit),
                            ("→Korean".to_string(), body, lang_hit),
                        ],
                        *w_diff,
                    ))
                );
                assert_eq!(
                    build_mode_with_lang_spans(
                        DisplayMode::Translate,
                        &same,
                        false,
                        theme,
                        mode_hit,
                        lang_hit,
                    ),
                    Some((
                        vec![
                            ("Translate".to_string(), body, mode_hit),
                            (" ".to_string(), body, None),
                            ((*label).to_string(), *label_style, lang_hit),
                            ("→English".to_string(), body, lang_hit),
                        ],
                        *w_same,
                    ))
                );

                for languages in [&diff, &same] {
                    assert_eq!(
                        build_mode_with_lang_spans(
                            DisplayMode::Transcribe,
                            languages,
                            false,
                            theme,
                            mode_hit,
                            lang_hit,
                        ),
                        Some((
                            vec![
                                ("Transcribe".to_string(), body, mode_hit),
                                (" ".to_string(), body, None),
                                ((*label).to_string(), *label_style, lang_hit),
                            ],
                            *w_transcribe,
                        ))
                    );
                }
            }
        }
    }
}

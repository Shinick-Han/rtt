//! Role-based gray-scale theme palette, CLI `--theme` parsing, `NO_COLOR` override,
//! and startup OSC 11 terminal background auto-detection (R3-1 & R3-2).

use std::time::Duration;

use ratatui::style::{Color, Modifier, Style};
use terminal_colorsaurus::{background_color, QueryOptions};

/// Maximum time spent waiting for an OSC 11 terminal background response during startup.
pub const AUTO_DETECT_TIMEOUT: Duration = Duration::from_millis(200);

/// Theme preference supplied via `--theme auto|dark|light|plain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// Query terminal background luminance once (OSC 11) before entering raw mode; fall back to `Plain`.
    #[default]
    Auto,
    /// Explicit dark gray-scale palette (`Color::Rgb`, no `DIM`).
    Dark,
    /// Explicit light gray-scale palette (`Color::Rgb`, no `DIM`).
    Light,
    /// Terminal default foreground/background (`BOLD`/`DIM` + ANSI red only).
    Plain,
}

impl ThemeChoice {
    /// Parses a `--theme` option value (`auto`, `dark`, `light`, `plain`).
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "dark" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            "plain" => Ok(Self::Plain),
            _ => Err(format!(
                "Unknown --theme value: {raw} (allowed: auto, dark, light, plain)"
            )),
        }
    }

    /// Returns the canonical lowercase CLI name of this choice.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Plain => "plain",
        }
    }
}

/// Concrete resolved theme palette providing role-based styles without setting background colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// Dark gray-scale palette (`Color::Rgb`, no `DIM` modifier).
    Dark,
    /// Light gray-scale palette (`Color::Rgb`, no `DIM` modifier).
    Light,
    /// Terminal default palette (`BOLD`/`DIM` + ANSI red only, matching R2 behavior).
    #[default]
    Plain,
}

impl Theme {
    /// Returns the canonical lowercase name of this resolved theme.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Plain => "plain",
        }
    }

    /// Role `primary` with `BOLD`: current sentence Korean translation (`Done` and `Pending`).
    #[must_use]
    pub fn primary_bold(self) -> Style {
        self.primary().add_modifier(Modifier::BOLD)
    }

    /// Role `primary` without `BOLD`: structured reply English lines.
    #[must_use]
    pub fn primary(self) -> Style {
        match self {
            Self::Dark => Style::default().fg(Color::Rgb(0xff, 0xff, 0xff)),
            Self::Light => Style::default().fg(Color::Rgb(0x00, 0x00, 0x00)),
            Self::Plain => Style::default(),
        }
    }

    /// Role `body`: past `Done` Korean translations and footer key names (`Enter`, `q`, `1-3`, `Esc`).
    #[must_use]
    pub fn body(self) -> Style {
        match self {
            Self::Dark => Style::default().fg(Color::Rgb(0xc8, 0xc8, 0xc8)),
            Self::Light => Style::default().fg(Color::Rgb(0x3c, 0x3c, 0x3c)),
            Self::Plain => Style::default(),
        }
    }

    /// Role `muted`: all English lines, reply Korean lines, reply numbers (`1`..`3`), `"Copied"`,
    /// past `Pending` translations, `"Translation failed"` (current & past), cost, footer descriptions & `·`,
    /// non-error alerts, spinner, and `"Suggesting…"`.
    #[must_use]
    pub fn muted(self) -> Style {
        match self {
            Self::Dark => Style::default().fg(Color::Rgb(0x8c, 0x8c, 0x8c)),
            Self::Light => Style::default().fg(Color::Rgb(0x70, 0x70, 0x70)),
            Self::Plain => Style::default().add_modifier(Modifier::DIM),
        }
    }

    /// Role `rule`: horizontal divider above replies and vertical scrollbar thumb.
    #[must_use]
    pub fn rule(self) -> Style {
        match self {
            Self::Dark => Style::default().fg(Color::Rgb(0x55, 0x55, 0x55)),
            Self::Light => Style::default().fg(Color::Rgb(0xc4, 0xc4, 0xc4)),
            Self::Plain => Style::default().add_modifier(Modifier::DIM),
        }
    }

    /// Role `danger`: error alert lines (source unavailable, reply error).
    #[must_use]
    pub fn danger(self) -> Style {
        match self {
            Self::Dark => Style::default().fg(Color::Rgb(0xf1, 0x4c, 0x4c)),
            Self::Light => Style::default().fg(Color::Rgb(0xc6, 0x28, 0x28)),
            Self::Plain => Style::default().fg(Color::Red),
        }
    }

    /// Role `recording`: active recording indicator (`●`), identical to [`Self::danger`] (U-5).
    #[must_use]
    pub fn recording(self) -> Style {
        self.danger()
    }

    /// Role `selected`: highlight background for the selected row in lists (U-5).
    ///
    /// This is the **only** role allowed to set a background color (or `REVERSED` in `plain`).
    #[must_use]
    pub fn selected(self) -> Style {
        match self {
            Self::Dark => Style::default().bg(Color::Rgb(0x37, 0x37, 0x3d)),
            Self::Light => Style::default().bg(Color::Rgb(0xe4, 0xe4, 0xe4)),
            Self::Plain => Style::default().add_modifier(Modifier::REVERSED),
        }
    }
}

/// Outcome of resolving a [`ThemeChoice`] at startup, including provenance for info logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeResolution {
    /// Resolved concrete theme palette.
    pub theme: Theme,
    /// Requested CLI choice.
    pub choice: ThemeChoice,
    /// `true` when `NO_COLOR` forced [`Theme::Plain`].
    pub forced_by_no_color: bool,
    /// `true` when OSC 11 auto-detection succeeded (`false` on fallback or non-auto choice).
    pub auto_detected: bool,
}

impl ThemeResolution {
    /// Logs a single startup `info` summary describing the chosen theme and detection status.
    pub fn log_info(&self) {
        log::info!(
            target: "rtt_tui",
            "theme={} (choice={}, no_color={}, auto_detected={})",
            self.theme.name(),
            self.choice.as_str(),
            self.forced_by_no_color,
            self.auto_detected
        );
    }
}

/// Returns `true` when the `NO_COLOR` environment variable is set to a non-empty value.
#[must_use]
pub fn is_no_color_env_set() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
}

/// Queries the terminal's background color once via OSC 11 (bounded by [`AUTO_DETECT_TIMEOUT`])
/// and classifies it into [`Theme::Dark`] or [`Theme::Light`] by perceived lightness.
///
/// Must be called **before** entering raw mode or the alternate screen. Returns `None` if the
/// terminal does not respond or does not support OSC 11.
#[must_use]
pub fn detect_terminal_theme() -> Option<Theme> {
    let mut opts = QueryOptions::default();
    opts.timeout = AUTO_DETECT_TIMEOUT;
    let bg = background_color(opts).ok()?;
    if bg.perceived_lightness() > 0.5 {
        Some(Theme::Light)
    } else {
        Some(Theme::Dark)
    }
}

/// Resolves `choice` using the live `NO_COLOR` environment variable and one-shot OSC 11 probing.
#[must_use]
pub fn resolve_theme(choice: ThemeChoice) -> ThemeResolution {
    resolve_theme_with(choice, is_no_color_env_set(), detect_terminal_theme)
}

/// Pure helper backing [`resolve_theme`] for deterministic unit testing.
pub fn resolve_theme_with<F>(choice: ThemeChoice, no_color: bool, detect: F) -> ThemeResolution
where
    F: FnOnce() -> Option<Theme>,
{
    if no_color {
        return ThemeResolution {
            theme: Theme::Plain,
            choice,
            forced_by_no_color: true,
            auto_detected: false,
        };
    }

    match choice {
        ThemeChoice::Dark => ThemeResolution {
            theme: Theme::Dark,
            choice,
            forced_by_no_color: false,
            auto_detected: false,
        },
        ThemeChoice::Light => ThemeResolution {
            theme: Theme::Light,
            choice,
            forced_by_no_color: false,
            auto_detected: false,
        },
        ThemeChoice::Plain => ThemeResolution {
            theme: Theme::Plain,
            choice,
            forced_by_no_color: false,
            auto_detected: false,
        },
        ThemeChoice::Auto => match detect() {
            Some(detected) => ThemeResolution {
                theme: detected,
                choice,
                forced_by_no_color: false,
                auto_detected: true,
            },
            None => ThemeResolution {
                theme: Theme::Plain,
                choice,
                forced_by_no_color: false,
                auto_detected: false,
            },
        },
    }
}

/// Extracts `--theme <value>` / `--theme=<value>` from an argument iterator (excluding argv[0]),
/// returning the parsed [`ThemeChoice`] (defaulting to [`ThemeChoice::Auto`]).
///
/// Unknown flags are ignored when `allow_other_flags` is `true` (used by `demo` for
/// `--exit-after-ms`), or rejected when `false`.
pub fn parse_theme_from_args<I, S>(args: I, allow_other_flags: bool) -> Result<ThemeChoice, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut choice = ThemeChoice::Auto;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s == "--theme" {
            let Some(val) = it.next() else {
                return Err(
                    "Missing value for --theme (allowed: auto, dark, light, plain)".to_string(),
                );
            };
            choice = ThemeChoice::parse(val.as_ref())?;
        } else if let Some(val) = s.strip_prefix("--theme=") {
            choice = ThemeChoice::parse(val)?;
        } else if !allow_other_flags {
            return Err(format!(
                "Unknown argument: {s} (Usage: rtt [--theme auto|dark|light|plain])"
            ));
        }
    }
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_four_theme_choices_default_and_rejects_invalid() {
        assert_eq!(
            parse_theme_from_args(Vec::<&str>::new(), false),
            Ok(ThemeChoice::Auto)
        );
        assert_eq!(
            parse_theme_from_args(["--theme", "auto"], false),
            Ok(ThemeChoice::Auto)
        );
        assert_eq!(
            parse_theme_from_args(["--theme", "dark"], false),
            Ok(ThemeChoice::Dark)
        );
        assert_eq!(
            parse_theme_from_args(["--theme=light"], false),
            Ok(ThemeChoice::Light)
        );
        assert_eq!(
            parse_theme_from_args(["--theme", "PLAIN"], false),
            Ok(ThemeChoice::Plain)
        );
        assert_eq!(
            parse_theme_from_args(["--theme", "sepia"], false).unwrap_err(),
            "Unknown --theme value: sepia (allowed: auto, dark, light, plain)"
        );
        assert_eq!(
            parse_theme_from_args(["--theme"], false).unwrap_err(),
            "Missing value for --theme (allowed: auto, dark, light, plain)"
        );
        assert_eq!(
            parse_theme_from_args(["--unknown"], false).unwrap_err(),
            "Unknown argument: --unknown (Usage: rtt [--theme auto|dark|light|plain])"
        );
        assert_eq!(
            parse_theme_from_args(["--exit-after-ms", "5000", "--theme", "dark"], true),
            Ok(ThemeChoice::Dark)
        );
    }

    #[test]
    fn no_color_overrides_all_choices_without_invoking_auto_detector() {
        for choice in [
            ThemeChoice::Auto,
            ThemeChoice::Dark,
            ThemeChoice::Light,
            ThemeChoice::Plain,
        ] {
            let mut called = false;
            let res = resolve_theme_with(choice, true, || {
                called = true;
                Some(Theme::Dark)
            });
            assert_eq!(res.theme, Theme::Plain);
            assert!(res.forced_by_no_color);
            assert!(!res.auto_detected);
            assert!(!called, "NO_COLOR must skip OSC 11 probing");
        }
    }

    #[test]
    fn auto_uses_detected_theme_and_falls_back_to_plain_on_failure() {
        let dark = resolve_theme_with(ThemeChoice::Auto, false, || Some(Theme::Dark));
        assert_eq!(dark.theme, Theme::Dark);
        assert!(dark.auto_detected);

        let light = resolve_theme_with(ThemeChoice::Auto, false, || Some(Theme::Light));
        assert_eq!(light.theme, Theme::Light);
        assert!(light.auto_detected);

        let fallback = resolve_theme_with(ThemeChoice::Auto, false, || None);
        assert_eq!(fallback.theme, Theme::Plain);
        assert!(!fallback.auto_detected);
    }

    #[test]
    fn palette_roles_match_spec_with_no_bg_and_no_dim_on_dark_and_light() {
        // Dark palette exact RGB values
        assert_eq!(
            Theme::Dark.primary_bold(),
            Style::default()
                .fg(Color::Rgb(0xff, 0xff, 0xff))
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            Theme::Dark.primary(),
            Style::default().fg(Color::Rgb(0xff, 0xff, 0xff))
        );
        assert_eq!(
            Theme::Dark.body(),
            Style::default().fg(Color::Rgb(0xc8, 0xc8, 0xc8))
        );
        assert_eq!(
            Theme::Dark.muted(),
            Style::default().fg(Color::Rgb(0x8c, 0x8c, 0x8c))
        );
        assert_eq!(
            Theme::Dark.rule(),
            Style::default().fg(Color::Rgb(0x55, 0x55, 0x55))
        );
        assert_eq!(
            Theme::Dark.danger(),
            Style::default().fg(Color::Rgb(0xf1, 0x4c, 0x4c))
        );
        assert_eq!(Theme::Dark.recording(), Theme::Dark.danger());
        assert_eq!(
            Theme::Dark.selected(),
            Style::default().bg(Color::Rgb(0x37, 0x37, 0x3d))
        );

        // Light palette exact RGB values
        assert_eq!(
            Theme::Light.primary_bold(),
            Style::default()
                .fg(Color::Rgb(0x00, 0x00, 0x00))
                .add_modifier(Modifier::BOLD)
        );
        assert_eq!(
            Theme::Light.primary(),
            Style::default().fg(Color::Rgb(0x00, 0x00, 0x00))
        );
        assert_eq!(
            Theme::Light.body(),
            Style::default().fg(Color::Rgb(0x3c, 0x3c, 0x3c))
        );
        assert_eq!(
            Theme::Light.muted(),
            Style::default().fg(Color::Rgb(0x70, 0x70, 0x70))
        );
        assert_eq!(
            Theme::Light.rule(),
            Style::default().fg(Color::Rgb(0xc4, 0xc4, 0xc4))
        );
        assert_eq!(
            Theme::Light.danger(),
            Style::default().fg(Color::Rgb(0xc6, 0x28, 0x28))
        );
        assert_eq!(Theme::Light.recording(), Theme::Light.danger());
        assert_eq!(
            Theme::Light.selected(),
            Style::default().bg(Color::Rgb(0xe4, 0xe4, 0xe4))
        );

        // Neither Dark nor Light ever uses DIM; only `selected` sets a background color.
        for theme in [Theme::Dark, Theme::Light] {
            for style in [
                theme.primary_bold(),
                theme.primary(),
                theme.body(),
                theme.muted(),
                theme.rule(),
                theme.danger(),
                theme.recording(),
            ] {
                assert!(!style.add_modifier.contains(Modifier::DIM));
                assert_eq!(style.bg, None);
            }
            assert!(!theme.selected().add_modifier.contains(Modifier::DIM));
        }

        // Plain palette uses default fg + BOLD/DIM + ANSI red only, no bg; selected uses REVERSED.
        assert_eq!(
            Theme::Plain.primary_bold(),
            Style::default().add_modifier(Modifier::BOLD)
        );
        assert_eq!(Theme::Plain.primary(), Style::default());
        assert_eq!(Theme::Plain.body(), Style::default());
        assert_eq!(
            Theme::Plain.muted(),
            Style::default().add_modifier(Modifier::DIM)
        );
        assert_eq!(
            Theme::Plain.rule(),
            Style::default().add_modifier(Modifier::DIM)
        );
        assert_eq!(Theme::Plain.danger(), Style::default().fg(Color::Red));
        assert_eq!(Theme::Plain.recording(), Theme::Plain.danger());
        assert_eq!(
            Theme::Plain.selected(),
            Style::default().add_modifier(Modifier::REVERSED)
        );
    }
}

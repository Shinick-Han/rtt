//! Command-line argument parsing for `rtt` (docs/session-plan.md U-10, docs/mic-plan.md MU-6,
//! docs/lang-plan.md U-L5).
//!
//! Supported invocation forms:
//! - `rtt [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe] [--from <tag>] [--to <code>]`
//! - `rtt [--theme ...] [--mode ...] [--mic ...] [--from <tag>] [--to <code>] play <file>`

use std::path::PathBuf;

use rtt_core::{CaptionLocale, Lang};
use rtt_session_core::{MicMode, WorkMode};

use crate::theme::ThemeChoice;

/// Parsed CLI options for launching `rtt` (U-10, MU-6, U-L5).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    /// Requested theme choice (`--theme auto|dark|light|plain`).
    pub theme: ThemeChoice,
    /// Optional operating mode override (`--mode record-only|transcribe|translate`).
    /// When `None`, falls back to `default_mode` in `tui.json`.
    pub mode: Option<WorkMode>,
    /// Optional microphone mode override (`--mic off|record|transcribe`, MU-6).
    /// When `None`, falls back to `default_mic` in `tui.json`.
    pub mic: Option<MicMode>,
    /// Optional one-shot translation target language override (`--to <code>`, U-L5).
    /// Applies to this run only and is not saved to `tui.json`.
    pub to: Option<Lang>,
    /// Optional initial Live Captions recognition locale (`--from <tag>`, U-L5).
    /// Dispatches `SessionCommand::SetCaptionLocale` on startup.
    pub from: Option<CaptionLocale>,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
    /// Whether `--version` was requested (`onboard-plan` B-2, U-6).
    pub version: bool,
}

const USAGE: &str = "Usage: rtt [--version] [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe] [--from <tag>] [--to <code>] [play <file>]";

/// Parses `rtt` command-line arguments (excluding `argv[0]`).
pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = CliArgs::default();
    let mut it = args.into_iter();

    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s == "--version" {
            out.version = true;
        } else if s == "--theme" {
            let Some(val) = it.next() else {
                return Err(
                    "Missing value for --theme (allowed: auto, dark, light, plain)".to_string(),
                );
            };
            out.theme = ThemeChoice::parse(val.as_ref())?;
        } else if let Some(val) = s.strip_prefix("--theme=") {
            out.theme = ThemeChoice::parse(val)?;
        } else if s == "--mode" {
            let Some(val) = it.next() else {
                return Err(
                    "Missing value for --mode (allowed: record-only, transcribe, translate)"
                        .to_string(),
                );
            };
            out.mode = Some(parse_work_mode(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--mode=") {
            out.mode = Some(parse_work_mode(val)?);
        } else if s == "--mic" {
            let Some(val) = it.next() else {
                return Err(
                    "Missing value for --mic (allowed: off, record, transcribe)".to_string()
                );
            };
            out.mic = Some(parse_mic_mode(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--mic=") {
            out.mic = Some(parse_mic_mode(val)?);
        } else if s == "--to" {
            let Some(val) = it.next() else {
                return Err(format!(
                    "Missing value for --to (allowed: {})",
                    allowed_lang_codes()
                ));
            };
            out.to = Some(parse_target_lang(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--to=") {
            out.to = Some(parse_target_lang(val)?);
        } else if s == "--from" {
            let Some(val) = it.next() else {
                return Err(format!(
                    "Missing value for --from (allowed: {})",
                    allowed_locale_tags()
                ));
            };
            out.from = Some(parse_caption_locale(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--from=") {
            out.from = Some(parse_caption_locale(val)?);
        } else if s == "play" {
            if out.play_file.is_some() {
                return Err(format!("Duplicate play argument ({USAGE})"));
            }
            let Some(file) = it.next() else {
                return Err(format!("Missing file path after play ({USAGE})"));
            };
            let trimmed = file.as_ref();
            if trimmed.is_empty() {
                return Err(format!("Empty file path for play ({USAGE})"));
            }
            out.play_file = Some(PathBuf::from(trimmed));
        } else {
            return Err(format!("Unknown argument: {s} ({USAGE})"));
        }
    }

    Ok(out)
}

fn parse_work_mode(raw: &str) -> Result<WorkMode, String> {
    WorkMode::parse(raw.trim()).ok_or_else(|| {
        format!("Unknown --mode value: {raw} (allowed: record-only, transcribe, translate)")
    })
}

fn parse_mic_mode(raw: &str) -> Result<MicMode, String> {
    MicMode::parse(raw.trim())
        .ok_or_else(|| format!("Unknown --mic value: {raw} (allowed: off, record, transcribe)"))
}

fn allowed_lang_codes() -> String {
    Lang::ALL
        .iter()
        .map(|l| l.code())
        .collect::<Vec<_>>()
        .join(", ")
}

fn allowed_locale_tags() -> String {
    CaptionLocale::ALL
        .iter()
        .map(|l| l.tag())
        .collect::<Vec<_>>()
        .join(", ")
}

fn parse_target_lang(raw: &str) -> Result<Lang, String> {
    Lang::from_code(raw.trim()).ok_or_else(|| {
        format!(
            "Unknown --to value: {raw} (allowed: {})",
            allowed_lang_codes()
        )
    })
}

fn parse_caption_locale(raw: &str) -> Result<CaptionLocale, String> {
    CaptionLocale::from_tag(raw.trim()).ok_or_else(|| {
        format!(
            "Unknown --from value: {raw} (allowed: {})",
            allowed_locale_tags()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u10_parses_defaults_mode_theme_and_play_subcommand() {
        assert_eq!(parse_cli_args(Vec::<&str>::new()), Ok(CliArgs::default()));

        let parsed = parse_cli_args([
            "--theme",
            "dark",
            "--mode",
            "record-only",
            "play",
            "C:\\audio\\회의 녹음.flac",
        ]);
        assert_eq!(
            parsed,
            Ok(CliArgs {
                theme: ThemeChoice::Dark,
                mode: Some(WorkMode::RecordOnly),
                mic: None,
                to: None,
                from: None,
                play_file: Some(PathBuf::from("C:\\audio\\회의 녹음.flac")),
                version: false,
            })
        );

        let eq_form = parse_cli_args(["play", "sample.wav", "--mode=transcribe", "--theme=light"]);
        assert_eq!(
            eq_form,
            Ok(CliArgs {
                theme: ThemeChoice::Light,
                mode: Some(WorkMode::Transcribe),
                mic: None,
                to: None,
                from: None,
                play_file: Some(PathBuf::from("sample.wav")),
                version: false,
            })
        );

        assert_eq!(parse_cli_args(["--version"]).map(|c| c.version), Ok(true));

        assert_eq!(
            parse_cli_args(["--mode", "translate"]).map(|c| c.mode),
            Ok(Some(WorkMode::Translate))
        );
    }

    #[test]
    fn mu6_parses_mic_flag_and_rejects_invalid_values() {
        assert_eq!(
            parse_cli_args(["--mic", "off"]).map(|c| c.mic),
            Ok(Some(MicMode::Off))
        );
        assert_eq!(
            parse_cli_args(["--mic", "record"]).map(|c| c.mic),
            Ok(Some(MicMode::Record))
        );
        assert_eq!(
            parse_cli_args(["--mic=transcribe", "--mode=translate"]).map(|c| (c.mic, c.mode)),
            Ok((Some(MicMode::Transcribe), Some(WorkMode::Translate)))
        );
        assert!(parse_cli_args(["--mic"]).is_err());
        assert!(parse_cli_args(["--mic", "both"]).is_err());
    }

    #[test]
    fn t7_parses_to_and_from_flags_and_reports_allowed_values_on_error() {
        assert_eq!(
            parse_cli_args(["--to", "ja", "--from", "ko-KR"]).map(|c| (c.to, c.from)),
            Ok((Some(Lang::Ja), Some(CaptionLocale::KoKr)))
        );
        assert_eq!(
            parse_cli_args(["--to=zh_hans", "--from=en-us"]).map(|c| (c.to, c.from)),
            Ok((Some(Lang::ZhHans), Some(CaptionLocale::EnUs)))
        );

        let bad_to = parse_cli_args(["--to", "xx"]).expect_err("invalid --to");
        assert!(bad_to.contains("--to"));
        assert!(bad_to.contains("ko"));
        assert!(bad_to.contains("zh-Hans"));

        let missing_to = parse_cli_args(["--to"]).expect_err("missing --to");
        assert!(missing_to.contains("--to"));
        assert!(missing_to.contains("en"));

        let bad_from = parse_cli_args(["--from", "xx-YY"]).expect_err("invalid --from");
        assert!(bad_from.contains("--from"));
        assert!(bad_from.contains("en-US"));
        assert!(bad_from.contains("ko-KR"));

        let missing_from = parse_cli_args(["--from"]).expect_err("missing --from");
        assert!(missing_from.contains("--from"));
        assert!(missing_from.contains("en-US"));
    }

    #[test]
    fn u10_rejects_invalid_mode_missing_values_and_unknown_flags() {
        assert_eq!(
            parse_cli_args(["--mode"]).unwrap_err(),
            "Missing value for --mode (allowed: record-only, transcribe, translate)"
        );
        assert_eq!(
            parse_cli_args(["--mode", "invalid"]).unwrap_err(),
            "Unknown --mode value: invalid (allowed: record-only, transcribe, translate)"
        );
        assert_eq!(
            parse_cli_args(["--theme", "sepia"]).unwrap_err(),
            "Unknown --theme value: sepia (allowed: auto, dark, light, plain)"
        );
        assert!(parse_cli_args(["play"])
            .unwrap_err()
            .starts_with("Missing file path after play (Usage: rtt "));
        assert!(parse_cli_args(["play", "a.wav", "play", "b.wav"])
            .unwrap_err()
            .starts_with("Duplicate play argument (Usage: rtt "));
        assert!(parse_cli_args(["--unknown"])
            .unwrap_err()
            .starts_with("Unknown argument: --unknown (Usage: rtt "));
    }

    #[test]
    fn onboard_t6_parses_version_flag_and_rejects_unknown_options_with_usage() {
        let v = parse_cli_args(["--version"]).expect("--version should parse");
        assert!(v.version);
        assert_eq!(v.theme, ThemeChoice::Auto);
        assert_eq!(v.mode, None);

        let v_with_theme = parse_cli_args(["--theme", "dark", "--version"])
            .expect("--version alongside valid flags");
        assert!(v_with_theme.version);
        assert_eq!(v_with_theme.theme, ThemeChoice::Dark);

        for bad in ["--ver", "--version=1", "-v", "--bogus"] {
            let err = parse_cli_args([bad]).expect_err("unknown option must fail");
            assert!(
                err.contains("--version"),
                "usage message should advertise --version, got: {err}"
            );
        }
    }
}

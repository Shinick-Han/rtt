//! Command-line argument parsing for `rtt-tui` (docs/session-plan.md U-10).
//!
//! Supported invocation forms:
//! - `rtt-tui [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate]`
//! - `rtt-tui [--theme ...] [--mode ...] play <file>`

use std::path::PathBuf;

use rtt_session_core::WorkMode;

use crate::theme::ThemeChoice;

/// Parsed CLI options for launching `rtt-tui` (U-10).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    /// Requested theme choice (`--theme auto|dark|light|plain`).
    pub theme: ThemeChoice,
    /// Optional operating mode override (`--mode record-only|transcribe|translate`).
    /// When `None`, falls back to `default_mode` in `tui.json`.
    pub mode: Option<WorkMode>,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
}

const USAGE: &str =
    "사용법: rtt-tui [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [play <파일>]";

/// Parses `rtt-tui` command-line arguments (excluding `argv[0]`).
pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = CliArgs::default();
    let mut it = args.into_iter();

    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s == "--theme" {
            let Some(val) = it.next() else {
                return Err("--theme 값이 필요합니다 (허용: auto, dark, light, plain)".to_string());
            };
            out.theme = ThemeChoice::parse(val.as_ref())?;
        } else if let Some(val) = s.strip_prefix("--theme=") {
            out.theme = ThemeChoice::parse(val)?;
        } else if s == "--mode" {
            let Some(val) = it.next() else {
                return Err(
                    "--mode 값이 필요합니다 (허용: record-only, transcribe, translate)".to_string(),
                );
            };
            out.mode = Some(parse_work_mode(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--mode=") {
            out.mode = Some(parse_work_mode(val)?);
        } else if s == "play" {
            if out.play_file.is_some() {
                return Err(format!("play 인자가 중복되었습니다 ({USAGE})"));
            }
            let Some(file) = it.next() else {
                return Err(format!("play 뒤에 파일 경로가 필요합니다 ({USAGE})"));
            };
            let trimmed = file.as_ref();
            if trimmed.is_empty() {
                return Err(format!("play 파일 경로가 비어 있습니다 ({USAGE})"));
            }
            out.play_file = Some(PathBuf::from(trimmed));
        } else {
            return Err(format!("알 수 없는 인자: {s} ({USAGE})"));
        }
    }

    Ok(out)
}

fn parse_work_mode(raw: &str) -> Result<WorkMode, String> {
    WorkMode::parse(raw.trim()).ok_or_else(|| {
        format!("알 수 없는 --mode 값: {raw} (허용: record-only, transcribe, translate)")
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
                play_file: Some(PathBuf::from("C:\\audio\\회의 녹음.flac")),
            })
        );

        let eq_form = parse_cli_args(["play", "sample.wav", "--mode=transcribe", "--theme=light"]);
        assert_eq!(
            eq_form,
            Ok(CliArgs {
                theme: ThemeChoice::Light,
                mode: Some(WorkMode::Transcribe),
                play_file: Some(PathBuf::from("sample.wav")),
            })
        );

        assert_eq!(
            parse_cli_args(["--mode", "translate"]).map(|c| c.mode),
            Ok(Some(WorkMode::Translate))
        );
    }

    #[test]
    fn u10_rejects_invalid_mode_missing_values_and_unknown_flags() {
        assert!(parse_cli_args(["--mode"]).is_err());
        assert!(parse_cli_args(["--mode", "invalid"]).is_err());
        assert!(parse_cli_args(["--theme", "sepia"]).is_err());
        assert!(parse_cli_args(["play"]).is_err());
        assert!(parse_cli_args(["play", "a.wav", "play", "b.wav"]).is_err());
        assert!(parse_cli_args(["--unknown"]).is_err());
    }
}

//! Command-line argument parsing for `lc-mic` (P1a: `dump`).

/// Parsed `lc-mic` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Inspect the Live Captions UIA tree, optionally invoking/expanding targets in sequence.
    Dump {
        /// Ordered list of AutomationId or Name targets to invoke/expand before dumping popups.
        invokes: Vec<String>,
        /// Temporarily apply RTT-style hiding (`WS_EX_TOOLWINDOW` + `SW_MINIMIZE`) around the run,
        /// then restore the original window state.
        hide: bool,
        /// Maximum wait in milliseconds for popup appearance after each `--invoke`.
        wait_ms: u64,
    },
}

/// Default popup settle wait after invoking/expanding a UIA element.
pub const DEFAULT_WAIT_MS: u64 = 1_000;

/// Usage text printed for `--help` or invalid arguments.
pub const USAGE: &str = "\
Usage:
  lc-mic dump [--invoke <AutomationId|Name>]... [--hide] [--wait-ms <ms>]

Notes:
  - Attaches to an already-running LiveCaptionsDesktopWindow (does not launch or close LiveCaptions.exe).
  - Caption text blocks (CaptionsTextBlock, ReadyToCaptionTextBlock) are always redacted.
  - Opened menus are closed via Esc and window visibility/style is restored on exit.";

/// Parses CLI arguments (`argv[0]` skipped).
pub fn parse_args<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter().skip(1);
    let Some(sub) = iter.next() else {
        return Err(format!("missing subcommand\n\n{USAGE}"));
    };

    match sub.as_ref() {
        "-h" | "--help" => Err(USAGE.to_string()),
        "dump" => {
            let mut invokes = Vec::new();
            let mut hide = false;
            let mut wait_ms = DEFAULT_WAIT_MS;

            while let Some(arg) = iter.next() {
                match arg.as_ref() {
                    "--invoke" => {
                        let val = iter.next().ok_or_else(|| {
                            "--invoke requires an AutomationId or Name".to_string()
                        })?;
                        let trimmed = val.as_ref().trim();
                        if trimmed.is_empty() {
                            return Err("--invoke value must not be empty".to_string());
                        }
                        invokes.push(trimmed.to_string());
                    }
                    "--hide" => {
                        hide = true;
                    }
                    "--wait-ms" => {
                        let val = iter
                            .next()
                            .ok_or_else(|| "--wait-ms requires a millisecond value".to_string())?;
                        wait_ms = val
                            .as_ref()
                            .parse::<u64>()
                            .map_err(|e| format!("invalid --wait-ms: {e}"))?;
                    }
                    "-h" | "--help" => return Err(USAGE.to_string()),
                    other => return Err(format!("unknown argument for dump: {other}\n\n{USAGE}")),
                }
            }

            Ok(Command::Dump {
                invokes,
                hide,
                wait_ms,
            })
        }
        other => Err(format!("unknown subcommand: {other}\n\n{USAGE}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dump_defaults_and_chained_invokes() {
        let cmd = parse_args(["lc-mic", "dump"]).expect("default dump");
        assert_eq!(
            cmd,
            Command::Dump {
                invokes: vec![],
                hide: false,
                wait_ms: DEFAULT_WAIT_MS,
            }
        );

        let chained = parse_args([
            "lc-mic",
            "dump",
            "--invoke",
            "SettingsButton",
            "--invoke",
            "Preferences",
            "--hide",
            "--wait-ms",
            "1500",
        ])
        .expect("chained dump");
        assert_eq!(
            chained,
            Command::Dump {
                invokes: vec!["SettingsButton".to_string(), "Preferences".to_string()],
                hide: true,
                wait_ms: 1500,
            }
        );
    }

    #[test]
    fn parse_rejects_missing_or_invalid_arguments() {
        assert!(parse_args(["lc-mic"]).is_err());
        assert!(parse_args(["lc-mic", "dump", "--invoke"]).is_err());
        assert!(parse_args(["lc-mic", "dump", "--invoke", "   "]).is_err());
        assert!(parse_args(["lc-mic", "dump", "--wait-ms", "abc"]).is_err());
        assert!(parse_args(["lc-mic", "unknown"]).is_err());
    }
}

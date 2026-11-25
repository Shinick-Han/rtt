//! Command-line argument parsing for `lc-mic`.

use crate::mic::HideStrategy;
use crate::reg::MAX_AUDIO_CAPTURE_MODE;

/// Registry sub-action under `lc-mic reg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegAction {
    /// Read `HKCU\Software\Microsoft\LiveCaptions\UI\AudioCaptureMode`.
    Get,
    /// Write `AudioCaptureMode` (`0..=3`), saving the original state for `restore`.
    Set(u32),
    /// Restore `AudioCaptureMode` to its saved pre-probe state.
    Restore,
}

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
    /// Read the current state of "Include microphone audio" via UI Automation.
    Get {
        /// Simulate RTT hidden state (`WS_EX_TOOLWINDOW` + minimized) before running.
        hide: bool,
        /// Strategy used to temporarily reveal a minimized window without stealing focus.
        hide_strategy: HideStrategy,
        /// Maximum wait in milliseconds per menu open step.
        wait_ms: u64,
    },
    /// Set "Include microphone audio" to `on` or `off` via UI Automation.
    Set {
        /// Desired state (`true` = on, `false` = off).
        on: bool,
        /// Simulate RTT hidden state (`WS_EX_TOOLWINDOW` + minimized) before running.
        hide: bool,
        /// Strategy used to temporarily reveal a minimized window without stealing focus.
        hide_strategy: HideStrategy,
        /// Maximum wait in milliseconds per menu open step.
        wait_ms: u64,
    },
    /// Read, write, or restore `AudioCaptureMode` in HKCU Registry.
    Reg {
        /// Registry sub-action.
        action: RegAction,
        /// Accepted on all commands for parity with P-1 rules (unused by pure registry I/O).
        hide: bool,
    },
}

/// Default popup settle wait after invoking/expanding a UIA element.
pub const DEFAULT_WAIT_MS: u64 = 1_500;

/// Usage text printed for `--help` or invalid arguments.
pub const USAGE: &str = "\
Usage:
  lc-mic dump [--invoke <AutomationId|Name>]... [--hide] [--wait-ms <ms>]
  lc-mic get [--hide] [--hide-strategy restore|offscreen] [--wait-ms <ms>]
  lc-mic set on|off [--hide] [--hide-strategy restore|offscreen] [--wait-ms <ms>]
  lc-mic reg get [--hide]
  lc-mic reg set <0-3> [--hide]
  lc-mic reg restore [--hide]

Notes:
  - Attaches to an already-running LiveCaptionsDesktopWindow (does not launch or close LiveCaptions.exe).
  - CaptionsScrollViewer (and its entire subtree), CaptionsTextBlock, and ReadyToCaptionTextBlock are always redacted.
  - Opened menus are closed via Collapse/Esc and window visibility/style/rect are restored without stealing focus.";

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
        "get" => {
            let (hide, hide_strategy, wait_ms) = parse_mic_flags(&mut iter, "get")?;
            Ok(Command::Get {
                hide,
                hide_strategy,
                wait_ms,
            })
        }
        "set" => {
            let Some(val_raw) = iter.next() else {
                return Err(format!("set requires 'on' or 'off'\n\n{USAGE}"));
            };
            let on = match val_raw.as_ref().trim().to_ascii_lowercase().as_str() {
                "on" => true,
                "off" => false,
                "-h" | "--help" => return Err(USAGE.to_string()),
                other => {
                    return Err(format!(
                        "set expects 'on' or 'off', got {other:?}\n\n{USAGE}"
                    ))
                }
            };
            let (hide, hide_strategy, wait_ms) = parse_mic_flags(&mut iter, "set")?;
            Ok(Command::Set {
                on,
                hide,
                hide_strategy,
                wait_ms,
            })
        }
        "reg" => {
            let Some(action_raw) = iter.next() else {
                return Err(format!(
                    "missing reg subcommand (get|set|restore)\n\n{USAGE}"
                ));
            };
            let mut hide = false;
            let action = match action_raw.as_ref() {
                "get" => RegAction::Get,
                "restore" => RegAction::Restore,
                "set" => {
                    let val_raw = iter
                        .next()
                        .ok_or_else(|| "reg set requires a value in 0..=3".to_string())?;
                    let val = val_raw
                        .as_ref()
                        .parse::<u32>()
                        .map_err(|e| format!("invalid reg set value: {e}"))?;
                    if val > MAX_AUDIO_CAPTURE_MODE {
                        return Err(format!(
                            "reg set value must be in 0..={MAX_AUDIO_CAPTURE_MODE}, got {val}"
                        ));
                    }
                    RegAction::Set(val)
                }
                "-h" | "--help" => return Err(USAGE.to_string()),
                other => return Err(format!("unknown reg subcommand: {other}\n\n{USAGE}")),
            };
            for extra in iter {
                match extra.as_ref() {
                    "--hide" => hide = true,
                    "-h" | "--help" => return Err(USAGE.to_string()),
                    other => return Err(format!("unknown argument for reg: {other}\n\n{USAGE}")),
                }
            }
            Ok(Command::Reg { action, hide })
        }
        other => Err(format!("unknown subcommand: {other}\n\n{USAGE}")),
    }
}

fn parse_mic_flags<I, S>(iter: &mut I, cmd_name: &str) -> Result<(bool, HideStrategy, u64), String>
where
    I: Iterator<Item = S>,
    S: AsRef<str>,
{
    let mut hide = false;
    let mut hide_strategy = HideStrategy::Restore;
    let mut wait_ms = DEFAULT_WAIT_MS;

    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "--hide" => hide = true,
            "--hide-strategy" => {
                let raw = iter.next().ok_or_else(|| {
                    "--hide-strategy requires 'restore' or 'offscreen'".to_string()
                })?;
                hide_strategy = HideStrategy::parse(raw.as_ref()).ok_or_else(|| {
                    format!(
                        "invalid --hide-strategy {:?} (expected 'restore' or 'offscreen')",
                        raw.as_ref()
                    )
                })?;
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
            other => {
                return Err(format!(
                    "unknown argument for {cmd_name}: {other}\n\n{USAGE}"
                ))
            }
        }
    }

    Ok((hide, hide_strategy, wait_ms))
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
    fn parse_get_and_set_with_hide_strategies() {
        assert_eq!(
            parse_args(["lc-mic", "get"]).expect("get"),
            Command::Get {
                hide: false,
                hide_strategy: HideStrategy::Restore,
                wait_ms: DEFAULT_WAIT_MS,
            }
        );
        assert_eq!(
            parse_args(["lc-mic", "get", "--hide", "--hide-strategy", "offscreen"])
                .expect("get offscreen"),
            Command::Get {
                hide: true,
                hide_strategy: HideStrategy::Offscreen,
                wait_ms: DEFAULT_WAIT_MS,
            }
        );
        assert_eq!(
            parse_args([
                "lc-mic",
                "set",
                "on",
                "--hide",
                "--hide-strategy",
                "restore"
            ])
            .expect("set on"),
            Command::Set {
                on: true,
                hide: true,
                hide_strategy: HideStrategy::Restore,
                wait_ms: DEFAULT_WAIT_MS,
            }
        );
        assert_eq!(
            parse_args(["lc-mic", "set", "off", "--wait-ms", "2000"]).expect("set off"),
            Command::Set {
                on: false,
                hide: false,
                hide_strategy: HideStrategy::Restore,
                wait_ms: 2000,
            }
        );
        assert!(parse_args(["lc-mic", "set"]).is_err());
        assert!(parse_args(["lc-mic", "set", "maybe"]).is_err());
        assert!(parse_args(["lc-mic", "get", "--hide-strategy", "magic"]).is_err());
    }

    #[test]
    fn parse_reg_commands_and_hide_flag() {
        assert_eq!(
            parse_args(["lc-mic", "reg", "get"]).expect("reg get"),
            Command::Reg {
                action: RegAction::Get,
                hide: false,
            }
        );
        assert_eq!(
            parse_args(["lc-mic", "reg", "set", "3", "--hide"]).expect("reg set"),
            Command::Reg {
                action: RegAction::Set(3),
                hide: true,
            }
        );
        assert_eq!(
            parse_args(["lc-mic", "reg", "restore"]).expect("reg restore"),
            Command::Reg {
                action: RegAction::Restore,
                hide: false,
            }
        );
        assert!(parse_args(["lc-mic", "reg", "set", "4"]).is_err());
        assert!(parse_args(["lc-mic", "reg"]).is_err());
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

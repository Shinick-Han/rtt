//! Command-line argument parsing for `rtt` (docs/session-plan.md U-10, docs/mic-plan.md MU-6,
//! docs/lang-plan.md U-L5).
//!
//! Supported invocation forms:
//! - `rtt [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe|room] [--from <tag>] [--to <code>] [--topic <text>] [--vault <name>] [--stt <backend>] [--no-diarize]`
//! - `rtt [--theme ...] [--mode ...] [--mic ...] [--from <tag>] [--to <code>] play <file>`

use std::path::PathBuf;

use rtt_core::{CaptionLocale, CliAgentKind, CliToolMode, Lang, SttBackend};
use rtt_runtime::{app::SessionSelector, APP_VERSION};
use rtt_session_core::{MicMode, WorkMode};

use crate::theme::ThemeChoice;

/// Default global hotkey for standalone voice dictation (`rtt dictate`).
pub const DEFAULT_DICTATE_HOTKEY: &str = "rctrl";

/// Shortcuts owned by the `--edit` draft editor; a global hotkey would swallow them.
const EDIT_SHORTCUTS: [&str; 6] = ["f2", "ctrl+s", "ctrl+y", "ctrl+v", "ctrl+w", "ctrl+u"];

/// Bare keys owned by the `rtt dictate` Control TUI; a global hotkey would swallow them.
pub(crate) const CONTROL_SHORTCUTS: [&str; 7] = ["m", "h", "r", "p", "t", "s", "q"];

/// Delivery mode for standalone voice dictation (`rtt dictate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DictateMode {
    /// Deliver finalized utterance text once after recording stops (default).
    #[default]
    Batch,
    /// Type live speech at the cursor, revising it as words become final (`--live`).
    Live,
    /// Open an interactive terminal draft editor before sending or copying (`--edit`).
    Edit,
}

/// Parsed CLI options for standalone voice dictation (`rtt dictate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictateCliArgs {
    /// Global hotkey (`"rctrl"` or a chord such as `"ctrl+shift+f9"`).
    pub hotkey: String,
    /// When `true`, hold the hotkey to speak (push-to-talk); when `false`, toggle start/stop.
    pub hold: bool,
    /// How transcribed text is delivered (`--live` or `--edit`; batch by default).
    pub mode: DictateMode,
    /// Optional target language for Soniox one-way translation (`--to <code>`).
    pub to: Option<Lang>,
    /// When `true`, sends `Enter` strictly after text delivery (`--submit`).
    pub submit: bool,
    /// When `true`, a paired phone or tablet browser supplies the microphone (`--remote`).
    pub remote: bool,
    /// Whether `-h` or `--help` was requested for `rtt dictate`.
    pub help: bool,
}

impl Default for DictateCliArgs {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_DICTATE_HOTKEY.to_string(),
            hold: false,
            mode: DictateMode::Batch,
            to: None,
            submit: false,
            remote: false,
            help: false,
        }
    }
}

/// Parsed CLI options for the usage summary (`rtt usage`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageCliArgs {
    /// Whether `-h` or `--help` was requested for `rtt usage`.
    pub help: bool,
}

/// Validated, in-memory reply coach override for this launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyOverride {
    /// Use the configured API model.
    Api,
    /// Resolve an existing agent session before starting the UI.
    Cli {
        /// Agent to resume.
        agent: CliAgentKind,
        /// Session ID or latest session.
        selector: SessionSelector,
        /// Directory hint for resolution.
        cwd: Option<PathBuf>,
        /// Validated tool policy.
        tool_mode: CliToolMode,
    },
}

/// Parsed CLI options for launching `rtt` (U-10, MU-6, U-L5).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    /// One-shot reply coach selection from the --reply-* options.
    pub reply_override: Option<ReplyOverride>,
    /// Requested theme choice (`--theme auto|dark|light|plain`).
    pub theme: ThemeChoice,
    /// Optional operating mode override (`--mode record-only|transcribe|translate`).
    /// When `None`, falls back to `default_mode` in `tui.json`.
    pub mode: Option<WorkMode>,
    /// Optional microphone mode override (`--mic off|record|transcribe|room`, MU-6).
    /// When `None`, falls back to `default_mic` in `tui.json`.
    pub mic: Option<MicMode>,
    /// Optional one-shot translation target language override (`--to <code>`, U-L5).
    /// Applies to this run only and is not saved to `tui.json`.
    pub to: Option<Lang>,
    /// Optional initial Live Captions recognition locale (`--from <tag>`, U-L5).
    /// Dispatches `SessionCommand::SetCaptionLocale` on startup.
    pub from: Option<CaptionLocale>,
    /// Optional session topic or domain hint (`--topic <text>`, `m1-context-plan` M1-C5).
    /// Overrides `config.json` `context_hint` for this run only.
    pub topic: Option<String>,
    /// Optional Obsidian context vault (`--vault <name>`, `"off"` disables, `m2-obsidian-rag-plan`
    /// M2-C6). Overrides `config.json` `context_vault` for this run only.
    pub vault: Option<String>,
    /// One-shot caption engine override.
    pub stt: Option<SttBackend>,
    /// Whether `--no-diarize` turns off speaker voices for this run only (M3); never saved.
    pub no_diarize: bool,
    /// Optional audio file path to open immediately in the player (`play <file>`).
    pub play_file: Option<PathBuf>,
    /// Whether `--merge-reviews` was requested (`review-plan` 4.3, R-16).
    pub merge_reviews: bool,
    /// Whether `--keys` was requested (`split-plan` 5.3).
    pub keys: bool,
    /// Whether `--version` was requested (`onboard-plan` B-2, U-6).
    pub version: bool,
    /// Whether `-h` or `--help` was requested (`en-plan` 11.3 H-1).
    pub help: bool,
    /// Standalone voice dictation subcommand (`rtt dictate [options]`).
    pub dictate: Option<DictateCliArgs>,
    /// Estimated API usage summary subcommand (`rtt usage [--help]`).
    pub usage: Option<UsageCliArgs>,
}

const USAGE: &str = "Usage: rtt [--help] [--version] [--keys] [--merge-reviews] [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe|room] [--from <tag>] [--to <code>] [--topic <text>] [--vault <name>] [--stt <backend>] [--no-diarize] [--reply-agent <agent>] [--reply-session <id|last>] [--reply-cwd <dir>] [--reply-tools <mode>] [play <file>] | rtt dictate [options] | rtt usage";
const DICTATE_USAGE: &str =
    "Usage: rtt dictate [--hotkey <chord>] [--hold] [--live | --edit] [--to <code>] [--submit] [--remote] [--help]";

/// Returns the formatted `--help` text for `rtt` (`en-plan` 11.3 H-3, H-4).
#[must_use]
pub fn help_text() -> String {
    let locale_tags: Vec<&str> = CaptionLocale::ALL.iter().map(|l| l.tag()).collect();
    let lang_codes: Vec<&str> = Lang::ALL.iter().map(|l| l.code()).collect();
    let read_only = CliAgentKind::ALL
        .into_iter()
        .filter(|agent| !agent.supports_tool_mode(CliToolMode::NoTools))
        .map(|agent| agent.label())
        .collect::<Vec<_>>()
        .join(", ");
    let locales_block = wrap_comma_list(&locale_tags, 80);
    let langs_block = wrap_comma_list(&lang_codes, 80);

    format!(
        "rtt {APP_VERSION}\n\
         Real-time captions, translation and reply suggestions for Windows Live Captions.\n\
         \n\
         Usage:\n\
         \x20\x20rtt [options]              Start live captions\n\
         \x20\x20rtt [options] play <file>  Open an audio file\n\
         \x20\x20rtt dictate [options]      Voice-type into any focused window\n\
         \x20\x20rtt usage                  Show estimated API usage summary\n\
         \n\
         Options:\n\
         \x20\x20--mode <mode>    Start mode: translate, transcribe, record-only\n\
         \x20\x20--mic <mode>     Microphone: off, record, transcribe, room\n\
         \x20\x20--from <tag>     Caption language (see below)\n\
         \x20\x20--to <code>      Translate to, this run only (see below)\n\
         \x20\x20--topic <text>   Session topic or domain hint, this run only\n\
         \x20\x20--vault <name>   Obsidian vault for context (\"off\" to disable), this run only\n\
         \x20\x20--stt <backend>  Caption engine: live-captions, openai, soniox (this run only)\n\
         \x20\x20--no-diarize     Turn off speaker voices, this run only\n\
         \x20\x20--reply-agent <agent>  api, claude, codex, pi, opencode or agy (this run only)\n\
         \x20\x20--reply-session <id|last>  Continue a CLI session (default: last)\n\
         \x20\x20--reply-cwd <dir>      Limit the latest session search to this directory\n\
         \x20\x20--reply-tools <mode>   none, no-tools or read-only\n\
         \x20\x20                       Read-only required for {read_only}\n\
         \x20\x20--theme <name>   Colors: auto, dark, light, plain\n\
         \x20\x20--merge-reviews  Merge approved meeting briefs and exit\n\
         \x20\x20--keys           Print active key bindings and exit\n\
         \x20\x20--version        Print the version\n\
         \x20\x20-h, --help       Print this help\n\
         \n\
         Caption languages (--from):\n\
         {locales_block}\n\
         \n\
         Translate to (--to):\n\
         {langs_block}\n\
         \n\
         In the app: Tab switches tabs, F10 changes languages, q quits.\n"
    )
}

fn wrap_comma_list(items: &[&str], max_width: usize) -> String {
    let mut lines = Vec::new();
    let mut current = String::from("  ");

    for (idx, item) in items.iter().enumerate() {
        let is_last = idx + 1 == items.len();
        let token = if is_last {
            (*item).to_string()
        } else {
            format!("{item},")
        };

        if current.len() == 2 {
            current.push_str(&token);
        } else if current.len() + 1 + token.len() <= max_width {
            current.push(' ');
            current.push_str(&token);
        } else {
            lines.push(current);
            current = format!("  {token}");
        }
    }

    if current.len() > 2 {
        lines.push(current);
    }

    lines.join("\n")
}

/// Returns the formatted `--help` text for `rtt dictate`.
#[must_use]
pub fn dictate_help_text() -> String {
    let lang_codes: Vec<&str> = Lang::ALL.iter().map(|l| l.code()).collect();
    let langs_block = wrap_comma_list(&lang_codes, 80);

    format!(
        "rtt dictate {APP_VERSION}\n\
         Voice-type into any focused terminal, CLI agent, or app using Soniox STT.\n\
         \n\
         Usage:\n\
         \x20\x20rtt dictate [options]\n\
         \n\
         Options:\n\
         \x20\x20--hotkey <key>    Global hotkey (default: {DEFAULT_DICTATE_HOTKEY}; e.g. ctrl+shift+f9)\n\
         \x20\x20--hold            Push-to-talk: hold to speak, release to type\n\
         \x20\x20--live            Type live speech at the cursor while you speak\n\
         \x20\x20--edit            Edit a draft first; F2/Ctrl+S sends, Ctrl+Y copies\n\
         \x20\x20--to <code>       Translate speech into target language before typing\n\
         \x20\x20--submit          Press Enter automatically after typing text\n\
         \x20\x20--remote          Speak from a phone or tablet browser (scan a QR code)\n\
         \x20\x20-h, --help        Print this help\n\
         \n\
         Target languages (--to):\n\
         {langs_block}\n\
         \n\
         Control TUI keys (without --edit):\n\
         \x20\x20m Live/Batch    h Hold/Toggle    r Remote on/off    p Show/hide QR\n\
         \x20\x20t Translate     s Auto-Enter     q or Ctrl+C Quit\n\
         Changes made with these keys are saved to dictate.json. Command-line flags\n\
         override the saved settings for one run and are not saved.\n\
         \n\
         Note: With rctrl, Right Ctrl chords are disabled. Use Left Ctrl for shortcuts:\n\
         Ctrl+C to quit, and Ctrl+S/Y/V/W/U in --edit.\n\
         --live --hold needs rctrl or a key without modifiers (e.g. pause, f13).\n\
         --live and --edit cannot be used together.\n\
         --remote needs tailcat 0.8.0 or later (scoop install tailcat). The local\n\
         hotkey and --hold keep working with it; --edit cannot be used with it.\n\
         Do not switch tabs in the same terminal window while using --live or --submit.\n\
         Requires SONIOX_API_KEY (saved in rtt F1 Settings or environment).\n"
    )
}

/// Returns the formatted `--help` text for `rtt usage`.
#[must_use]
pub fn usage_help_text() -> String {
    format!(
        "rtt usage {APP_VERSION}\n\
         Show estimated local API usage from usage.json.\n\
         \n\
         Usage:\n\
         \x20\x20rtt usage [--help]\n\
         \n\
         Displays today, last 7 days, this month, all-time totals, and recent daily\n\
         usage from %LOCALAPPDATA%\\RTT\\usage.json (or RTT_DATA_DIR).\n"
    )
}

/// Parses `rtt` command-line arguments (excluding `argv[0]`).
pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<S> = args.into_iter().collect();
    if args.first().is_some_and(|a| a.as_ref() == "dictate") {
        let dictate = parse_dictate_args(&args[1..])?;
        return Ok(CliArgs {
            dictate: Some(dictate),
            ..CliArgs::default()
        });
    }
    if args.first().is_some_and(|a| a.as_ref() == "usage") {
        let usage = parse_usage_args(&args[1..])?;
        return Ok(CliArgs {
            usage: Some(usage),
            ..CliArgs::default()
        });
    }
    if args.iter().any(|a| matches!(a.as_ref(), "-h" | "--help")) {
        return Ok(CliArgs {
            help: true,
            ..CliArgs::default()
        });
    }

    let mut out = CliArgs::default();
    let (mut agent_name, mut selector, mut cwd, mut tools) = (None, None, None, None);
    let mut it = args.into_iter();

    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s == "--version" {
            out.version = true;
        } else if s == "--keys" {
            out.keys = true;
        } else if s.starts_with("--reply-") {
            let (flag, inline) = s.split_once('=').map_or((s, None), |(f, v)| (f, Some(v)));
            let value = inline
                .map(str::to_owned)
                .or_else(|| it.next().map(|v| v.as_ref().to_owned()))
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("Missing value for {flag}"))?;
            match flag {
                "--reply-agent" => agent_name = Some(value),
                "--reply-session" => {
                    selector = Some(if value == "last" {
                        SessionSelector::Last
                    } else {
                        SessionSelector::Id(value)
                    })
                }
                "--reply-cwd" => cwd = Some(PathBuf::from(value)),
                "--reply-tools" => {
                    tools = Some(
                        CliToolMode::parse(&value)
                            .ok_or("Expected --reply-tools none, no-tools or read-only")?,
                    )
                }
                _ => return Err(format!("Unknown argument: {flag} ({USAGE})")),
            }
        } else if s == "--stt" {
            let val = it
                .next()
                .ok_or("Missing value for --stt (allowed: live-captions, openai, soniox)")?;
            out.stt = Some(parse_stt(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--stt=") {
            out.stt = Some(parse_stt(val)?);
        } else if s == "--no-diarize" {
            out.no_diarize = true;
        } else if s == "--merge-reviews" {
            out.merge_reviews = true;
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
                    "Missing value for --mic (allowed: off, record, transcribe, room)".to_string(),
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
        } else if s == "--topic" {
            let Some(val) = it.next() else {
                return Err("Missing value for --topic (session topic text)".to_string());
            };
            out.topic = Some(parse_topic(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--topic=") {
            out.topic = Some(parse_topic(val)?);
        } else if s == "--vault" {
            let Some(val) = it.next() else {
                return Err("Missing value for --vault (vault name, or off)".to_string());
            };
            out.vault = Some(parse_vault(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--vault=") {
            out.vault = Some(parse_vault(val)?);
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

    out.reply_override = match agent_name.as_deref() {
        None | Some("api") if selector.is_some() || cwd.is_some() || tools.is_some() => {
            return Err(
                "--reply-session, --reply-cwd and --reply-tools require a CLI --reply-agent".into(),
            );
        }
        None => None,
        Some("api") => Some(ReplyOverride::Api),
        Some(name) => {
            let agent = CliAgentKind::parse(name)
                .ok_or("Expected --reply-agent api, claude, codex, pi, opencode or agy")?;
            let tool_mode = tools.unwrap_or_else(|| agent.default_tool_mode());
            if !agent.supports_tool_mode(tool_mode) {
                return Err(format!(
                    "{} does not support No tools. Use --reply-tools read-only.",
                    agent.label()
                ));
            }
            Some(ReplyOverride::Cli {
                agent,
                selector: selector.unwrap_or(SessionSelector::Last),
                cwd,
                tool_mode,
            })
        }
    };
    Ok(out)
}

fn parse_usage_args<S: AsRef<str>>(args: &[S]) -> Result<UsageCliArgs, String> {
    if args.iter().any(|a| matches!(a.as_ref(), "-h" | "--help")) {
        return Ok(UsageCliArgs { help: true });
    }
    match args.first() {
        None => Ok(UsageCliArgs { help: false }),
        Some(arg) => Err(format!(
            "Unknown argument for rtt usage: {} (Usage: rtt usage [--help])",
            arg.as_ref()
        )),
    }
}

fn parse_dictate_args<S: AsRef<str>>(args: &[S]) -> Result<DictateCliArgs, String> {
    if args.iter().any(|a| matches!(a.as_ref(), "-h" | "--help")) {
        return Ok(DictateCliArgs {
            help: true,
            ..DictateCliArgs::default()
        });
    }

    let mut out = DictateCliArgs::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_ref();
        if s == "--hold" {
            out.hold = true;
        } else if s == "--submit" {
            out.submit = true;
        } else if s == "--remote" {
            out.remote = true;
        } else if s == "--live" || s == "--edit" {
            let mode = if s == "--live" {
                DictateMode::Live
            } else {
                DictateMode::Edit
            };
            if out.mode != DictateMode::Batch && out.mode != mode {
                return Err("--live and --edit cannot be used together".to_string());
            }
            out.mode = mode;
        } else if s == "--hotkey" {
            let val = it
                .next()
                .ok_or("Missing value for --hotkey (e.g. rctrl or ctrl+shift+f9)")?;
            out.hotkey = parse_dictate_hotkey(val.as_ref())?;
        } else if let Some(val) = s.strip_prefix("--hotkey=") {
            out.hotkey = parse_dictate_hotkey(val)?;
        } else if s == "--to" {
            let val = it.next().ok_or_else(|| {
                format!("Missing value for --to (allowed: {})", allowed_lang_codes())
            })?;
            out.to = Some(parse_target_lang(val.as_ref())?);
        } else if let Some(val) = s.strip_prefix("--to=") {
            out.to = Some(parse_target_lang(val)?);
        } else {
            return Err(format!("Unknown dictate argument: {s} ({DICTATE_USAGE})"));
        }
    }

    validate_dictate_mode_hotkey(&out)?;
    Ok(out)
}

/// Rejects flags and hotkeys that cannot work with the selected mode, regardless of flag order.
fn validate_dictate_mode_hotkey(args: &DictateCliArgs) -> Result<(), String> {
    use rtt_uicommon::hotkey::{parse_hotkey, parse_hotkey_trigger, HotkeyTrigger};

    if args.remote && args.mode == DictateMode::Edit {
        return Err("--remote cannot be used with --edit".to_string());
    }

    let hotkey = &args.hotkey;
    let Some(HotkeyTrigger::Chord(chord)) = parse_hotkey_trigger(hotkey) else {
        return Ok(());
    };
    match args.mode {
        DictateMode::Live if args.hold && chord.chord_modifiers() != 0 => Err(format!(
            "Invalid --hotkey for --live --hold: {hotkey} (text cannot be typed while modifier \
             keys are held; drop --hold to toggle, or use --hotkey rctrl or a bare key such as \
             pause)"
        )),
        DictateMode::Edit
            if EDIT_SHORTCUTS
                .iter()
                .any(|shortcut| parse_hotkey(shortcut) == Some(chord)) =>
        {
            Err(format!(
                "Invalid --hotkey for --edit: {hotkey} is an editor shortcut (reserved: {})",
                EDIT_SHORTCUTS.join(", ")
            ))
        }
        DictateMode::Batch | DictateMode::Live
            if CONTROL_SHORTCUTS
                .iter()
                .any(|shortcut| parse_hotkey(shortcut) == Some(chord)) =>
        {
            Err(format!(
                "Invalid --hotkey: {hotkey} is a dictate control shortcut (reserved: {})",
                CONTROL_SHORTCUTS.join(", ")
            ))
        }
        _ => Ok(()),
    }
}

fn parse_dictate_hotkey(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty value for --hotkey (e.g. rctrl or ctrl+shift+f9)".to_string());
    }
    let parsed = rtt_uicommon::hotkey::parse_hotkey_trigger(trimmed).ok_or_else(|| {
        format!("Invalid --hotkey value: {trimmed} (example: rctrl, ctrl+shift+f9)")
    })?;
    match parsed {
        rtt_uicommon::hotkey::HotkeyTrigger::RightCtrl => Ok("rctrl".to_string()),
        rtt_uicommon::hotkey::HotkeyTrigger::Chord(chord) => {
            if chord.is_bare_enter() {
                return Err(
                    "Invalid --hotkey: bare Enter cannot be used as the global dictation hotkey"
                        .to_string(),
                );
            }
            if chord.is_ctrl_c() {
                return Err(
                    "Invalid --hotkey: Ctrl+C cannot be used as the global dictation hotkey"
                        .to_string(),
                );
            }
            Ok(trimmed.to_string())
        }
    }
}

fn parse_work_mode(raw: &str) -> Result<WorkMode, String> {
    WorkMode::parse(raw.trim()).ok_or_else(|| {
        format!("Unknown --mode value: {raw} (allowed: record-only, transcribe, translate)")
    })
}

fn parse_mic_mode(raw: &str) -> Result<MicMode, String> {
    MicMode::parse(raw.trim()).ok_or_else(|| {
        format!("Unknown --mic value: {raw} (allowed: off, record, transcribe, room)")
    })
}

fn parse_stt(raw: &str) -> Result<SttBackend, String> {
    SttBackend::parse(raw).ok_or_else(|| {
        format!("Unknown --stt value: {raw} (allowed: live-captions, openai, soniox)")
    })
}

fn parse_topic(raw: &str) -> Result<String, String> {
    let topic = raw.trim();
    if topic.is_empty() {
        return Err("Empty value for --topic (session topic text)".to_string());
    }
    Ok(topic.to_string())
}

fn parse_vault(raw: &str) -> Result<String, String> {
    let vault = raw.trim();
    if vault.is_empty() {
        return Err("Empty value for --vault (vault name, or off)".to_string());
    }
    Ok(vault.to_string())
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
    fn agy_requires_read_only() {
        assert!(matches!(
            parse_cli_args(["--reply-agent", "agy"])
                .unwrap()
                .reply_override,
            Some(ReplyOverride::Cli {
                agent: CliAgentKind::Agy,
                tool_mode: CliToolMode::ReadOnly,
                ..
            })
        ));
        let error = parse_cli_args(["--reply-agent=agy", "--reply-tools=no-tools"]).unwrap_err();
        assert!(error.contains("Antigravity") && error.contains("read-only"));
        assert!(help_text().contains("Antigravity"));
    }

    #[test]
    fn reply_launch_overrides() {
        assert_eq!(
            parse_cli_args(["--reply-agent=api"])
                .unwrap()
                .reply_override,
            Some(ReplyOverride::Api)
        );
        for agent in CliAgentKind::ALL {
            assert_eq!(
                parse_cli_args(["--reply-agent", agent.as_str()])
                    .unwrap()
                    .reply_override,
                Some(ReplyOverride::Cli {
                    agent,
                    selector: SessionSelector::Last,
                    cwd: None,
                    tool_mode: agent.default_tool_mode()
                })
            );
        }
        for args in [
            vec![
                "--reply-agent",
                "pi",
                "--reply-session",
                "id",
                "--reply-tools",
                "none",
                "--reply-cwd",
                "a b",
            ],
            vec![
                "--reply-tools=no-tools",
                "--reply-session=id",
                "--reply-cwd=a b",
                "--reply-agent=pi",
            ],
        ] {
            assert_eq!(
                parse_cli_args(args).unwrap().reply_override,
                Some(ReplyOverride::Cli {
                    agent: CliAgentKind::Pi,
                    selector: SessionSelector::Id("id".into()),
                    cwd: Some("a b".into()),
                    tool_mode: CliToolMode::NoTools
                })
            );
        }
        assert_eq!(
            parse_cli_args([
                "--reply-agent=codex",
                "--reply-session=last",
                "--reply-tools=read-only"
            ]),
            parse_cli_args(["--reply-agent=codex"])
        );
        for name in ["agent", "session", "cwd", "tools"] {
            let flag = format!("--reply-{name}");
            assert!(help_text().contains(&flag));
            assert!(parse_cli_args([&flag]).is_err());
            assert!(parse_cli_args([format!("{flag}=")]).is_err());
        }
    }

    #[test]
    fn reply_flags_require_a_compatible_agent() {
        for option in [
            "--reply-session=last",
            "--reply-cwd=.",
            "--reply-tools=none",
        ] {
            assert!(parse_cli_args([option])
                .unwrap_err()
                .contains("--reply-agent"));
            assert!(parse_cli_args(["--reply-agent=api", option]).is_err());
        }
        assert!(
            parse_cli_args(["--reply-agent", "codex", "--reply-tools", "none"])
                .unwrap_err()
                .contains("read-only")
        );
        assert!(parse_cli_args(["--reply-agent=unknown"]).is_err());
        assert!(parse_cli_args(["--reply-agent=pi", "--reply-tools=all"]).is_err());
    }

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
                topic: None,
                vault: None,
                reply_override: None,
                no_diarize: false,
                stt: None,
                play_file: Some(PathBuf::from("C:\\audio\\회의 녹음.flac")),
                merge_reviews: false,
                keys: false,
                version: false,
                help: false,
                dictate: None,
                usage: None,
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
                topic: None,
                vault: None,
                reply_override: None,
                no_diarize: false,
                stt: None,
                play_file: Some(PathBuf::from("sample.wav")),
                merge_reviews: false,
                keys: false,
                version: false,
                help: false,
                dictate: None,
                usage: None,
            })
        );

        assert_eq!(parse_cli_args(["--version"]).map(|c| c.version), Ok(true));
        assert_eq!(parse_cli_args(["--keys"]).map(|c| c.keys), Ok(true));
        assert_eq!(
            parse_cli_args(["--merge-reviews"]).map(|c| c.merge_reviews),
            Ok(true)
        );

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
        for args in [&["--mic", "room"][..], &["--mic=room"]] {
            assert_eq!(parse_cli_args(args).map(|c| c.mic), Ok(Some(MicMode::Room)));
        }
        let unknown = parse_cli_args(["--mic", "both"]).unwrap_err();
        assert!(
            unknown.contains("off, record, transcribe, room"),
            "{unknown}"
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
    fn m1_t6_parses_topic_flag_and_rejects_missing_or_blank_values() {
        assert_eq!(
            parse_cli_args(Vec::<&str>::new()).map(|c| c.topic),
            Ok(None)
        );
        assert_eq!(
            parse_cli_args(["--topic", "  Q3 budget review  "]).map(|c| c.topic),
            Ok(Some("Q3 budget review".to_string()))
        );
        assert_eq!(
            parse_cli_args(["--topic=Stackbite standup", "--mode=translate"])
                .map(|c| (c.topic, c.mode)),
            Ok((
                Some("Stackbite standup".to_string()),
                Some(WorkMode::Translate)
            ))
        );

        assert_eq!(
            parse_cli_args(["--topic"]).unwrap_err(),
            "Missing value for --topic (session topic text)"
        );
        for blank in [vec!["--topic", "   "], vec!["--topic="], vec!["--topic=  "]] {
            assert_eq!(
                parse_cli_args(blank.clone()).unwrap_err(),
                "Empty value for --topic (session topic text)",
                "{blank:?}"
            );
        }

        assert!(help_text()
            .contains("  --topic <text>   Session topic or domain hint, this run only\n"));
        assert!(parse_cli_args(["--bogus"])
            .unwrap_err()
            .contains("[--topic <text>]"));
    }

    #[test]
    fn m2_t6_parses_vault_flag_and_rejects_missing_or_blank_values() {
        assert_eq!(
            parse_cli_args(Vec::<&str>::new()).map(|c| c.vault),
            Ok(None)
        );
        assert_eq!(
            parse_cli_args(["--vault", "  Agent-Knowledge  "]).map(|c| c.vault),
            Ok(Some("Agent-Knowledge".to_string()))
        );
        assert_eq!(
            parse_cli_args(["--vault=off", "--topic=Standup"]).map(|c| (c.vault, c.topic)),
            Ok((Some("off".to_string()), Some("Standup".to_string())))
        );

        assert_eq!(
            parse_cli_args(["--vault"]).unwrap_err(),
            "Missing value for --vault (vault name, or off)"
        );
        for blank in [vec!["--vault", "   "], vec!["--vault="], vec!["--vault=  "]] {
            assert_eq!(
                parse_cli_args(blank.clone()).unwrap_err(),
                "Empty value for --vault (vault name, or off)",
                "{blank:?}"
            );
        }

        assert!(help_text().contains(
            "  --vault <name>   Obsidian vault for context (\"off\" to disable), this run only\n"
        ));
        assert!(parse_cli_args(["--bogus"])
            .unwrap_err()
            .contains("[--vault <name>]"));
    }

    #[test]
    fn parses_caption_engine_override() {
        for backend in [
            SttBackend::LiveCaptions,
            SttBackend::OpenAi,
            SttBackend::Soniox,
        ] {
            assert_eq!(
                parse_cli_args(["--stt", backend.as_str()]).unwrap().stt,
                Some(backend)
            );
        }
        assert_eq!(
            parse_cli_args(["--stt=soniox"]).unwrap().stt,
            Some(SttBackend::Soniox)
        );
        assert!(parse_cli_args(["--stt", "invalid"]).is_err());
        assert!(parse_cli_args(["--stt"]).is_err());
    }

    #[test]
    fn m3_parses_no_diarize_flag() {
        assert_eq!(
            parse_cli_args(Vec::<&str>::new()).map(|c| c.no_diarize),
            Ok(false)
        );
        assert_eq!(
            parse_cli_args(["--mode=translate", "--no-diarize"]).map(|c| (c.no_diarize, c.mode)),
            Ok((true, Some(WorkMode::Translate)))
        );
        assert!(help_text().contains("  --no-diarize     Turn off speaker voices, this run only\n"));
        assert!(parse_cli_args(["--bogus"])
            .unwrap_err()
            .contains("[--no-diarize]"));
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
            assert!(
                err.contains("[--help]"),
                "usage message should advertise [--help], got: {err}"
            );
        }
    }

    #[test]
    fn h6_parses_help_flag_anywhere_and_help_text_matches_contract() {
        for case in [
            vec!["--help"],
            vec!["-h"],
            vec!["--bogus", "--help"],
            vec!["--mode", "nope", "-h"],
            vec!["--help", "--version"],
        ] {
            let parsed = parse_cli_args(case.clone()).expect("help should override all args");
            assert!(parsed.help, "expected help=true for {case:?}");
        }

        let text = help_text();
        assert!(text.ends_with('\n'), "help_text must end with a newline");
        assert!(
            !text.ends_with("\n\n"),
            "help_text must end with a single newline"
        );
        assert_eq!(
            text.lines().next(),
            Some(format!("rtt {APP_VERSION}").as_str())
        );

        for line in text.lines() {
            assert!(
                line.chars().count() <= 80,
                "help_text line exceeds 80 columns ({}): {line}",
                line.chars().count()
            );
        }

        assert!(
            !text.chars().any(|c| matches!(
                c,
                '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}'
            )),
            "help_text must not contain Hangul"
        );

        for lang in Lang::ALL {
            assert!(
                text.contains(lang.code()),
                "help_text missing Lang code: {}",
                lang.code()
            );
        }
        for locale in CaptionLocale::ALL {
            assert!(
                text.contains(locale.tag()),
                "help_text missing CaptionLocale tag: {}",
                locale.tag()
            );
        }
    }

    #[test]
    fn parses_dictate_subcommand_flags_conflicts_and_help() {
        let defaults = parse_cli_args(["dictate"]).expect("dictate defaults");
        let default_dictate = defaults.dictate.expect("dictate subcommand");
        assert_eq!(default_dictate.hotkey, "rctrl");
        assert!(!default_dictate.hold);
        assert_eq!(default_dictate, DictateCliArgs::default());

        let hold_default = parse_cli_args(["dictate", "--hold"]).expect("dictate --hold defaults");
        let hold_dictate = hold_default.dictate.expect("dictate hold subcommand");
        assert_eq!(hold_dictate.hotkey, "rctrl");
        assert!(hold_dictate.hold);

        let rctrl_upper = parse_cli_args(["dictate", "--hotkey", " RCTRL "])
            .expect("case-insensitive rctrl")
            .dictate
            .unwrap();
        assert_eq!(rctrl_upper.hotkey, "rctrl");

        let full = parse_cli_args([
            "dictate",
            "--hotkey",
            "ctrl+shift+f9",
            "--hold",
            "--to",
            "en",
            "--submit",
        ])
        .expect("dictate full flags");
        assert_eq!(
            full.dictate,
            Some(DictateCliArgs {
                hotkey: "ctrl+shift+f9".to_string(),
                hold: true,
                mode: DictateMode::Batch,
                to: Some(Lang::En),
                submit: true,
                remote: false,
                help: false,
            })
        );

        let help = parse_cli_args(["dictate", "--help"]).expect("dictate --help");
        assert!(help.dictate.as_ref().is_some_and(|d| d.help));
        for line in dictate_help_text().lines() {
            assert!(
                line.chars().count() <= 80,
                "dictate_help_text exceeds 80 columns ({}): {line}",
                line.chars().count()
            );
        }

        // Reject dangerous hotkey conflicts and unsupported rctrl combinations/aliases.
        for bad_chord in [
            "enter",
            "Return",
            "ctrl+c",
            "Control+C",
            "ctrl+a+b",
            "rightctrl",
            "rcontrol",
            "alt+rctrl",
            "ctrl+rctrl",
            "rctrl+a",
        ] {
            assert!(
                parse_cli_args(["dictate", "--hotkey", bad_chord]).is_err(),
                "expected conflict/invalid error for {bad_chord}"
            );
        }
        // Reject removed draft flags (anti-defensive-build CUT).
        for removed in ["--toggle", "--ptt", "--topic=foo", "--paste=ctrl+v"] {
            assert!(
                parse_cli_args(["dictate", removed]).is_err(),
                "expected removed option error for {removed}"
            );
        }
        assert!(parse_cli_args(["dictate", "--hotkey", "ctrl+bogus"]).is_err());
        assert!(parse_cli_args(["dictate", "--bogus"]).is_err());
    }

    fn dictate_args(flags: &[&str]) -> Result<DictateCliArgs, String> {
        parse_dictate_args(flags)
    }

    #[test]
    fn dictate_mode_parses_live_and_edit_and_rejects_both() {
        assert_eq!(dictate_args(&[]).unwrap().mode, DictateMode::Batch);
        assert_eq!(dictate_args(&["--live"]).unwrap().mode, DictateMode::Live);
        assert_eq!(dictate_args(&["--edit"]).unwrap().mode, DictateMode::Edit);
        for flags in [["--live", "--edit"], ["--edit", "--live"]] {
            assert_eq!(
                dictate_args(&flags).unwrap_err(),
                "--live and --edit cannot be used together"
            );
        }
    }

    #[test]
    fn dictate_live_hold_rejects_modifier_chords_in_any_flag_order() {
        assert_eq!(
            dictate_args(&["--live", "--hold"]).unwrap().hotkey,
            DEFAULT_DICTATE_HOTKEY
        );
        for key in ["rctrl", "pause", "insert", "f13"] {
            let args = dictate_args(&["--live", "--hold", "--hotkey", key]).unwrap();
            assert_eq!((args.mode, args.hold), (DictateMode::Live, true), "{key}");
        }
        for chord in ["ctrl+shift+f9", "alt+f9", "shift+f9", "win+f9"] {
            for flags in [
                ["--live", "--hold", "--hotkey", chord],
                ["--hotkey", chord, "--hold", "--live"],
            ] {
                let err = dictate_args(&flags).unwrap_err();
                assert!(err.contains("modifier keys are held"), "{flags:?}: {err}");
                assert!(err.contains("--hotkey rctrl"), "{flags:?}: {err}");
            }
        }
        // Toggle mode releases the chord before typing, and batch hold is unchanged.
        assert!(dictate_args(&["--live", "--hotkey", "ctrl+shift+f9"]).is_ok());
        assert!(dictate_args(&["--hold", "--hotkey", "ctrl+shift+f9"]).is_ok());
    }

    #[test]
    fn dictate_edit_rejects_editor_shortcuts_in_any_flag_order() {
        for key in [
            "f2",
            "ctrl+s",
            "ctrl+y",
            "ctrl+v",
            "ctrl+w",
            "ctrl+u",
            "Control+S",
        ] {
            for flags in [["--edit", "--hotkey", key], ["--hotkey", key, "--edit"]] {
                let err = dictate_args(&flags).unwrap_err();
                assert!(err.contains("editor shortcut"), "{flags:?}: {err}");
            }
            assert!(
                dictate_args(&["--hotkey", key]).is_ok(),
                "batch must still accept {key}"
            );
        }
        assert!(dictate_args(&["--edit"]).is_ok());
        for key in ["ctrl+shift+f9", "ctrl+shift+s", "ctrl+f2"] {
            assert!(
                dictate_args(&["--edit", "--hotkey", key]).is_ok(),
                "--edit must accept {key}"
            );
        }
    }

    #[test]
    fn dictate_remote_accepts_live_to_and_submit() {
        assert!(!dictate_args(&[]).unwrap().remote);
        let batch = DictateCliArgs {
            remote: true,
            ..DictateCliArgs::default()
        };
        assert_eq!(dictate_args(&["--remote"]).unwrap(), batch);
        assert_eq!(
            dictate_args(&["--remote", "--live"]).unwrap(),
            DictateCliArgs {
                mode: DictateMode::Live,
                ..batch.clone()
            }
        );
        assert_eq!(
            dictate_args(&["--remote", "--to", "en", "--submit"]).unwrap(),
            DictateCliArgs {
                to: Some(Lang::En),
                submit: true,
                ..batch
            }
        );
    }

    #[test]
    fn dictate_remote_rejects_edit_and_accepts_hold_and_hotkey_in_any_flag_order() {
        for flags in [["--remote", "--edit"], ["--edit", "--remote"]] {
            assert_eq!(
                dictate_args(&flags).unwrap_err(),
                "--remote cannot be used with --edit",
                "{flags:?}"
            );
        }

        for (flags, mode, hold, hotkey) in [
            (
                &["--remote", "--hold"][..],
                DictateMode::Batch,
                true,
                "rctrl",
            ),
            (&["--hold", "--remote"], DictateMode::Batch, true, "rctrl"),
            (
                &["--live", "--hold", "--remote"],
                DictateMode::Live,
                true,
                "rctrl",
            ),
            (
                &["--remote", "--hotkey", "rctrl"],
                DictateMode::Batch,
                false,
                "rctrl",
            ),
            (
                &["--hotkey", "pause", "--remote"],
                DictateMode::Batch,
                false,
                "pause",
            ),
            (
                &["--remote", "--hotkey=f24"],
                DictateMode::Batch,
                false,
                "f24",
            ),
        ] {
            let expected = DictateCliArgs {
                hotkey: hotkey.to_string(),
                hold,
                mode,
                remote: true,
                ..DictateCliArgs::default()
            };
            assert_eq!(dictate_args(flags).unwrap(), expected, "{flags:?}");
        }

        // --remote does not lift the --live --hold modifier-chord restriction.
        for flags in [
            ["--remote", "--live", "--hold", "--hotkey", "ctrl+shift+f9"],
            ["--hotkey", "ctrl+shift+f9", "--hold", "--live", "--remote"],
        ] {
            let err = dictate_args(&flags).unwrap_err();
            assert!(err.contains("modifier keys are held"), "{flags:?}: {err}");
        }
    }

    #[test]
    fn dictate_batch_and_live_reject_bare_control_shortcuts_in_any_flag_order() {
        for key in ["m", "h", "r", "p", "t", "s", "q", "M"] {
            for flags in [
                &["--hotkey", key][..],
                &["--live", "--hotkey", key],
                &["--hotkey", key, "--live"],
                &["--hold", "--remote", "--hotkey", key],
            ] {
                assert_eq!(
                    dictate_args(flags).unwrap_err(),
                    format!(
                        "Invalid --hotkey: {key} is a dictate control shortcut \
                         (reserved: m, h, r, p, t, s, q)"
                    ),
                    "{flags:?}"
                );
            }
            assert!(
                dictate_args(&["--edit", "--hotkey", key]).is_ok(),
                "--edit must accept {key}"
            );
        }
        for key in ["ctrl+m", "alt+q", "f2", "pause", "rctrl"] {
            for flags in [&["--hotkey", key][..], &["--live", "--hotkey", key]] {
                assert_eq!(dictate_args(flags).unwrap().hotkey, key, "{flags:?}");
            }
        }
    }

    #[test]
    fn dictate_help_lists_modes_within_80_columns_and_english_only() {
        let text = dictate_help_text();
        for needle in [
            "  --live            Type live speech at the cursor while you speak\n",
            "Do not switch tabs in the same terminal window while using --live or --submit.\n",
            "--edit",
            "  --remote          Speak from a phone or tablet browser (scan a QR code)\n",
            "scoop install tailcat",
            "Left Ctrl",
            "Ctrl+C",
            "Ctrl+S/Y/V/W/U",
            "Control TUI keys (without --edit):\n",
            "saved to dictate.json",
        ] {
            assert!(text.contains(needle), "help missing {needle}");
        }
        for flag in ["--live", "--edit", "--remote"] {
            assert!(DICTATE_USAGE.contains(flag), "usage missing {flag}");
        }
        for line in text.lines() {
            assert!(line.chars().count() <= 80, "over 80 columns: {line}");
        }
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
        assert!(
            !text.chars().any(|c| matches!(
                c,
                '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}'
            )),
            "dictate_help_text must not contain Hangul"
        );
    }

    #[test]
    fn usage_subcommand_parses_help_first_and_rejects_unknown_arguments() {
        let cases: [(&[&str], bool); 4] = [
            (&["usage"], false),
            (&["usage", "-h"], true),
            (&["usage", "--help"], true),
            (&["usage", "--bad", "--help"], true),
        ];
        for (args, help) in cases {
            assert_eq!(
                parse_cli_args(args),
                Ok(CliArgs {
                    usage: Some(UsageCliArgs { help }),
                    ..CliArgs::default()
                }),
                "{args:?}"
            );
        }
        assert_eq!(
            parse_cli_args(["usage", "--bad"]),
            Err("Unknown argument for rtt usage: --bad (Usage: rtt usage [--help])".to_string())
        );
    }

    #[test]
    fn usage_help_texts_fit_80_columns_and_are_english_only() {
        assert!(USAGE.ends_with(" | rtt usage"));
        assert!(help_text()
            .contains("\n  rtt usage                  Show estimated API usage summary\n"));

        let text = usage_help_text();
        assert!(text.starts_with(&format!("rtt usage {APP_VERSION}\n")));
        assert!(text.contains("\n  rtt usage [--help]\n"));
        assert!(text.contains("%LOCALAPPDATA%\\RTT\\usage.json (or RTT_DATA_DIR)"));
        for text in [help_text(), text] {
            for line in text.lines() {
                assert!(line.chars().count() <= 80, "over 80 columns: {line}");
            }
            assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
            assert!(
                !text.chars().any(|c| matches!(
                    c,
                    '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}'
                )),
                "help must not contain Hangul: {text}"
            );
        }
    }
}

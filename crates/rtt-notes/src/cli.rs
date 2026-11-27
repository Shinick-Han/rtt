//! External CLI discovery and bounded process execution (`notes-plan` N-X5, N-X6).

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use thiserror::Error;

/// Default timeout for note export and listing CLI calls (N-X6).
pub const CLI_TIMEOUT: Duration = Duration::from_secs(30);

/// Timeout for `--version` verification calls during CLI discovery (N-X5, N-X6).
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum character length of sanitized user-facing error snippets (notes-plan 4.7).
pub const MAX_ERROR_CHARS: usize = 120;

/// Maximum bytes read from a child process stream to prevent unbounded memory growth.
const MAX_PIPE_BYTES: usize = 4 * 1024 * 1024;

/// Supported external note CLIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliKind {
    /// `@bitefoundry/obsidian` CLI (`bitefoundry-obsidian`).
    Obsidian,
    /// `@bitefoundry/notion` CLI (`notion`).
    Notion,
}

impl CliKind {
    /// npm package name under `@bitefoundry/`.
    #[must_use]
    pub const fn npm_package(self) -> &'static str {
        match self {
            Self::Obsidian => "obsidian",
            Self::Notion => "notion",
        }
    }

    /// Expected stdout prefix from `--version` (N-X5).
    #[must_use]
    pub const fn version_prefix(self) -> &'static str {
        match self {
            Self::Obsidian => "bitefoundry-obsidian ",
            Self::Notion => "notion ",
        }
    }

    /// Candidate native executable names for the current platform (N-X5).
    ///
    /// On Windows, never probes `obsidian.exe` so the desktop app is never launched.
    #[must_use]
    pub const fn executable_names(self) -> &'static [&'static str] {
        #[cfg(windows)]
        {
            match self {
                Self::Obsidian => &["bitefoundry-obsidian.exe"],
                Self::Notion => &["notion.exe"],
            }
        }
        #[cfg(not(windows))]
        {
            match self {
                Self::Obsidian => &["bitefoundry-obsidian", "obsidian"],
                Self::Notion => &["notion"],
            }
        }
    }
}

/// Captured output of a completed CLI invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Process exit code, or `None` if terminated by signal.
    pub exit_code: Option<i32>,
    /// Captured UTF-8 stdout (lossy).
    pub stdout: String,
    /// Captured UTF-8 stderr (lossy).
    pub stderr: String,
}

/// Low-level failure while running an external CLI process.
#[derive(Debug, Error)]
pub enum CliError {
    /// Failed to spawn the executable.
    #[error("could not start process: {0}")]
    Spawn(#[source] std::io::Error),
    /// Process did not complete before the configured timeout.
    #[error("timed out after {}s", timeout.as_secs())]
    Timeout {
        /// Timeout duration that was exceeded.
        timeout: Duration,
    },
    /// Failed while waiting on the child process.
    #[error("process wait failed: {0}")]
    Wait(#[source] std::io::Error),
}

/// Abstraction for executing external CLI binaries (N-X10).
pub trait CliRunner: Send + Sync {
    /// Runs `program` with `args`, returning captured output or an error if spawning
    /// fails or `timeout` elapses.
    fn run(
        &self,
        program: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<CliOutput, CliError>;
}

/// Real process runner using `std::process::Command` with `CREATE_NO_WINDOW`, null stdin,
/// piped stdout/stderr, and strict timeout termination (N-X6).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCliRunner;

impl CliRunner for SystemCliRunner {
    fn run(
        &self,
        program: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<CliOutput, CliError> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(CliError::Spawn)?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let stdout_reader = thread::spawn(move || read_capped(stdout_pipe));
        let stderr_reader = thread::spawn(move || read_capped(stderr_pipe));

        let deadline = Instant::now() + timeout;
        let mut sleep_ms = 2u64;
        let status = loop {
            match child.try_wait().map_err(CliError::Wait)? {
                Some(status) => break Some(status),
                None => {
                    let now = Instant::now();
                    if now >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    let pause = Duration::from_millis(sleep_ms).min(remaining);
                    thread::sleep(pause);
                    sleep_ms = (sleep_ms * 2).min(15);
                }
            }
        };

        let stdout_bytes = stdout_reader.join().unwrap_or_default();
        let stderr_bytes = stderr_reader.join().unwrap_or_default();

        let Some(status) = status else {
            return Err(CliError::Timeout { timeout });
        };

        Ok(CliOutput {
            exit_code: status.code(),
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        })
    }
}

fn read_capped<R: Read>(pipe: Option<R>) -> Vec<u8> {
    let Some(pipe) = pipe else {
        return Vec::new();
    };
    let mut buf = Vec::new();
    let _ = pipe.take(MAX_PIPE_BYTES as u64).read_to_end(&mut buf);
    buf
}

/// Returns `true` if `path` is a disallowed shell wrapper (`.cmd`, `.bat`, `.ps1`, `cmd.exe`).
#[must_use]
pub fn is_disallowed_wrapper(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(OsStr::to_str) {
        if name.eq_ignore_ascii_case("cmd.exe") {
            return true;
        }
    }
    if let Some(ext) = path.extension().and_then(OsStr::to_str) {
        return ext.eq_ignore_ascii_case("cmd")
            || ext.eq_ignore_ascii_case("bat")
            || ext.eq_ignore_ascii_case("ps1");
    }
    false
}

/// Searches `path_var` (a `PATH`-style list of directories) for the verified native binary
/// of `kind` (N-X5).
///
/// For each directory in `path_var`, checks `<dir>/node_modules/@bitefoundry/<pkg>/bin/<exe>`
/// first, then `<dir>/<exe>`. Each existing file is verified with `--version` (5 s timeout)
/// to ensure stdout starts with the expected prefix.
#[must_use]
pub fn find_cli(kind: CliKind, path_var: &OsStr, runner: &dyn CliRunner) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let version_args = vec!["--version".to_string()];

    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }

        let npm_bin_dir = dir
            .join("node_modules")
            .join("@bitefoundry")
            .join(kind.npm_package())
            .join("bin");

        for exe in kind.executable_names() {
            let candidates = [npm_bin_dir.join(exe), dir.join(exe)];
            for candidate in candidates {
                if is_disallowed_wrapper(&candidate) || !seen.insert(candidate.clone()) {
                    continue;
                }
                if !candidate.is_file() {
                    continue;
                }
                if verify_cli_version(&candidate, kind, &version_args, runner) {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

fn verify_cli_version(
    candidate: &Path,
    kind: CliKind,
    version_args: &[String],
    runner: &dyn CliRunner,
) -> bool {
    match runner.run(candidate, version_args, VERSION_TIMEOUT) {
        Ok(out) => {
            let ok = out.exit_code == Some(0)
                && out.stdout.trim_start().starts_with(kind.version_prefix());
            if !ok {
                log::debug!(
                    "cli version check rejected candidate: kind={kind:?} exit={:?}",
                    out.exit_code
                );
            }
            ok
        }
        Err(err) => {
            log::debug!("cli version check failed: kind={kind:?} err={err}");
            false
        }
    }
}

/// Structured failure from a `--json` CLI command (N-X6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCliFailure {
    /// Machine-readable `error.code` when returned by the CLI.
    pub code: Option<String>,
    /// Sanitized user-facing error message (<= 120 chars, no note body).
    pub message: String,
    /// Process exit code, if any.
    pub exit_code: Option<i32>,
}

/// Evaluates a `--json` CLI output according to N-X6.
///
/// Succeeds iff exit code is 0 and the parsed JSON does not contain `"ok": false`.
/// Logs only the command label, exit code, and `error.code` (never arguments or note text).
pub fn parse_json_cli_output(
    cmd_label: &str,
    output: &CliOutput,
) -> Result<Value, ParsedCliFailure> {
    let parsed: Option<Value> = serde_json::from_str(output.stdout.trim()).ok();
    let json_ok_false = parsed
        .as_ref()
        .and_then(|v| v.get("ok"))
        .and_then(Value::as_bool)
        == Some(false);

    if output.exit_code == Some(0) && !json_ok_false {
        return Ok(parsed.unwrap_or(Value::Null));
    }

    let (code, raw_msg) = extract_json_error(parsed.as_ref());
    let message = match raw_msg {
        Some(msg) if !msg.trim().is_empty() => sanitize_error_message(&msg),
        _ => match output.exit_code {
            Some(c) => format!("exit code {c}"),
            None => "process terminated".to_string(),
        },
    };

    log::warn!(
        "notes cli failed: cmd={cmd_label} exit={:?} error_code={:?}",
        output.exit_code,
        code
    );

    Err(ParsedCliFailure {
        code,
        message,
        exit_code: output.exit_code,
    })
}

fn extract_json_error(value: Option<&Value>) -> (Option<String>, Option<String>) {
    let Some(val) = value else {
        return (None, None);
    };
    let Some(err_val) = val.get("error") else {
        return (None, None);
    };
    if let Some(s) = err_val.as_str() {
        return (None, Some(s.to_string()));
    }
    if let Some(obj) = err_val.as_object() {
        let code = obj
            .get("code")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let msg = obj
            .get("message")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        return (code, msg);
    }
    (None, None)
}

/// Sanitizes an error string to a single line of at most [`MAX_ERROR_CHARS`] characters.
#[must_use]
pub fn sanitize_error_message(raw: &str) -> String {
    let mut collapsed = String::with_capacity(raw.len().min(MAX_ERROR_CHARS));
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    let trimmed = collapsed.trim();
    let count = trimmed.chars().count();
    if count <= MAX_ERROR_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_ERROR_CHARS - 1).collect();
    out.push('…');
    out
}

/// Converts a [`CliError`] into a sanitized user-facing error message and logs safely.
#[must_use]
pub fn format_cli_run_error(cmd_label: &str, err: &CliError) -> String {
    let (code, msg) = match err {
        CliError::Timeout { .. } => ("timeout", "timed out".to_string()),
        CliError::Spawn(io) => ("spawn", sanitize_error_message(&io.to_string())),
        CliError::Wait(io) => ("wait", sanitize_error_message(&io.to_string())),
    };
    log::warn!("notes cli failed: cmd={cmd_label} exit=None error_code=Some(\"{code}\")");
    msg
}

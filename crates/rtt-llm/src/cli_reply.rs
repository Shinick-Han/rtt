//! Direct CLI execution, streaming, and routing for the reply coach.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use rtt_core::{
    CancelToken, CliAgentKind as Agent, CliToolMode, LlmAvailability, LlmError, ReplyBackend,
    ReplyOutput, ReplyRequest, ReplySuggester, SharedReplyBackend,
};
use serde_json::Value;

use crate::{format_cli_reply_stdin, LlmSwitch};

/// A direct executable invocation. The prompt is supplied separately via stdin.
#[derive(Clone, Debug, Default)]
pub struct SpawnSpec {
    /// Executable path.
    pub program: PathBuf,
    /// Individual arguments including any node script.
    pub args: Vec<OsString>,
    /// Optional working directory.
    pub cwd: Option<PathBuf>,
    /// Process-local overrides to the inherited environment.
    pub env: Vec<(OsString, OsString)>,
}

/// Parent ends of a child's pipes.
pub struct SpawnedPipes {
    /// Write end closed immediately after sending the turn.
    pub stdin: Box<dyn Write + Send>,
    /// Agent events or discovery JSON.
    pub stdout: Box<dyn Read + Send>,
    /// Drained separately from events.
    pub stderr: Box<dyn Read + Send>,
}

/// Process lifetime owned by the caller.
pub trait ProcessTreeHandle: Send {
    /// Poll for exit without waiting.
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
    /// Stop the owned process tree and release its pipes.
    fn terminate_tree(&mut self);
}

/// Process adapter shared by discovery and generation.
pub trait CliProcessSpawner: Send + Sync {
    /// Resolve the direct executable and optional script before spawning.
    fn resolve(&self, name: &str) -> io::Result<SpawnSpec> {
        resolve_cli_entrypoint(name)
    }
    /// Start a process with three independent pipes.
    fn spawn_piped(
        &self,
        spec: &SpawnSpec,
    ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)>;
}

/// Portable fallback for tests and platforms without Windows jobs. Kills the direct child.
#[derive(Default)]
pub struct StdProcessSpawner;

impl ProcessTreeHandle for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }
    fn terminate_tree(&mut self) {
        let _ = self.kill();
        let _ = self.wait();
    }
}

impl CliProcessSpawner for StdProcessSpawner {
    fn spawn_piped(
        &self,
        spec: &SpawnSpec,
    ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
        let mut cmd = Command::new(&spec.program);
        if let Some(dir) = &spec.cwd {
            cmd.current_dir(dir);
        }
        let mut child = cmd
            .args(&spec.args)
            .envs(spec.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            child.terminate_tree();
            return Err(io::Error::other("Missing process pipe"));
        };
        Ok((
            Box::new(child),
            SpawnedPipes {
                stdin: Box::new(stdin),
                stdout: Box::new(stdout),
                stderr: Box::new(stderr),
            },
        ))
    }
}

/// Find a direct PATH executable, expanding only standard npm shims on Windows.
pub fn resolve_cli_entrypoint(name: &str) -> io::Result<SpawnSpec> {
    let paths = env::var_os("PATH").unwrap_or_default();
    entrypoint(
        name,
        &env::split_paths(&paths)
            .filter(|p| p.is_absolute())
            .collect::<Vec<_>>(),
        cfg!(windows),
    )
}

fn entrypoint(name: &str, dirs: &[PathBuf], windows: bool) -> io::Result<SpawnSpec> {
    let find = |file: &str| dirs.iter().map(|d| d.join(file)).find(|p| p.is_file());
    let direct = |program| SpawnSpec {
        program,
        ..Default::default()
    };
    let exe = if windows {
        format!("{name}.exe")
    } else {
        name.into()
    };
    if let Some(path) = find(&exe) {
        return Ok(direct(path));
    }
    if windows {
        if let Some(cmd) = find(&format!("{name}.cmd")) {
            let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Unsupported npm shim");
            let dir = cmd.parent().ok_or_else(invalid)?;
            let shim = fs::read_to_string(&cmd)?;
            let re = regex::Regex::new(
                r#"(?im)(?:^|&)\s*("%_prog%"\s+)?"%dp0%\\(node_modules\\[^"\r\n%]+)"[ \t]+%\*[ \t]*\r?$"#
            ).map_err(|_|invalid())?;
            let parts = re.captures(&shim).ok_or_else(invalid)?;
            let target: PathBuf = dir.join(parts[2].split('\\').collect::<PathBuf>());
            if target.is_file() {
                let ext = target.extension().and_then(|s| s.to_str());
                if parts.get(1).is_none() && ext == Some("exe") {
                    return Ok(direct(target));
                }
                if parts.get(1).is_some() && matches!(ext, Some("js" | "cjs" | "mjs")) {
                    let local = dir.join("node.exe");
                    let mut spec = direct(if local.is_file() {
                        local
                    } else {
                        find("node.exe").ok_or(io::ErrorKind::NotFound)?
                    });
                    spec.args.push(target.into());
                    return Ok(spec);
                }
            }
            return Err(invalid());
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

pub(crate) fn cli_error(message: &str) -> LlmError {
    LlmError::Cli(message.into())
}

pub(crate) fn check_cancel(cancel: &CancelToken) -> Result<(), LlmError> {
    if cancel.is_cancelled() {
        Err(LlmError::Cancelled)
    } else {
        Ok(())
    }
}

fn stderr_hint(stream: impl Read) -> Option<&'static str> {
    let mut hint = None;
    for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
        if hint.is_some() {
            continue;
        }
        let line = String::from_utf8_lossy(&line).to_ascii_lowercase();
        if line.trim().is_empty() || line.contains("warning") || line.contains("warn ") {
            continue;
        }
        // Keep only a fixed classification. Arbitrary CLI diagnostics can include the whole prompt.
        hint = Some(
            if line.contains("session not found") || line.contains("conversation not found") {
                "Session not found. Choose another session."
            } else if line.contains("auth") || line.contains("login") {
                "Sign in to the selected CLI."
            } else {
                "Check the CLI installation and session."
            },
        );
    }
    hint
}

pub(crate) fn run(
    spawner: &dyn CliProcessSpawner,
    spec: &SpawnSpec,
    input: &str,
    cancel: &CancelToken,
    mut line: impl FnMut(&str),
) -> Result<(), LlmError> {
    const POLL: Duration = Duration::from_millis(50);
    check_cancel(cancel)?;
    let (
        mut handle,
        SpawnedPipes {
            mut stdin,
            stdout,
            stderr,
        },
    ) = spawner.spawn_piped(spec).map_err(|_| {
        cli_error("Cannot start CLI. Check its installation and working directory.")
    })?;
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        scope.spawn(move || {
            for item in BufReader::new(stdout).lines() {
                if tx.send(item).is_err() {
                    break;
                }
            }
        });
        let diagnostic = scope.spawn(move || stderr_hint(stderr));
        let writer = scope.spawn(move || {
            if !cancel.is_cancelled() {
                stdin.write_all(input.as_bytes())?;
            }
            io::Result::Ok(())
        });
        let status = (|| {
            loop {
                check_cancel(cancel)?;
                match rx.recv_timeout(POLL) {
                    Ok(Ok(s)) => line(&s),
                    Ok(Err(_)) => return Err(cli_error("Cannot read CLI output.")),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            loop {
                check_cancel(cancel)?;
                if let Some(status) = handle
                    .try_wait()
                    .map_err(|_| cli_error("Cannot check CLI exit status."))?
                {
                    return Ok(status);
                }
                thread::sleep(POLL);
            }
        })();
        if status.is_err() {
            handle.terminate_tree();
        }
        drop(handle);
        let status = status?;
        if !status.success() {
            let hint = diagnostic
                .join()
                .ok()
                .flatten()
                .unwrap_or("Check the selected CLI session.");
            return Err(cli_error(&format!("CLI exited with {status}. {hint}")));
        }
        if !matches!(writer.join(), Ok(Ok(()))) {
            return Err(cli_error("Could not deliver input to CLI."));
        }
        check_cancel(cancel)
    })
}

pub(crate) fn check_mode(agent: Agent, mode: CliToolMode) -> Result<(), LlmError> {
    if !agent.supports_tool_mode(mode) {
        return Err(cli_error(&format!(
            "{} CLI does not support No-tools mode. Switch to Read-only.",
            agent.label()
        )));
    }
    Ok(())
}

const AGY_READONLY_SETTINGS: &str = r#"{"toolPermission":"request-review","permissions":{"deny":["write_file(*)","command(*)","mcp(*)","read_url(*)","execute_url(*)"]}}"#;

// Keep wildcard denial first. OpenCode applies the last matching permission.
const OPENCODE_CONFIG: &str = r#"{"agent":{
    "rtt-notools":{"mode":"primary","permission":{"*":"deny"}},
    "rtt-readonly":{"mode":"primary","permission":{"*":"deny",
        "read":{"*":"allow","*.env":"deny","*.env.*":"deny"},
        "grep":"allow","glob":"allow","list":"allow"}}
}}"#;

impl SpawnSpec {
    pub(crate) fn args(&mut self, values: &[&str]) {
        self.args.extend(values.iter().map(OsString::from));
    }
}

fn turn_spec(
    target: &ReplyBackend,
    spawner: &dyn CliProcessSpawner,
    cancel: &CancelToken,
) -> Result<SpawnSpec, LlmError> {
    let ReplyBackend::CliSession {
        agent,
        session_id: id,
        session_path,
        cwd,
        tool_mode,
        ..
    } = target
    else {
        return Err(cli_error("Select a CLI session."));
    };
    check_cancel(cancel)?;
    check_mode(*agent, *tool_mode)?;
    crate::cli_sessions::validate_target(id, cwd.as_deref())?;
    let mut spec = spawner.resolve(agent.as_str()).map_err(|_| {
        cli_error(&format!(
            "Cannot resolve {}. Check PATH and the CLI installation.",
            agent.label()
        ))
    })?;
    spec.cwd = cwd.clone();
    let read = *tool_mode == CliToolMode::ReadOnly;
    match agent {
        Agent::Claude => {
            spec.args(&["-p", "--resume", id, "--output-format", "stream-json"]);
            spec.args(&["--verbose", "--include-partial-messages", "--safe-mode"]);
            if read {
                spec.args(&["--restricted"]);
            }
            spec.args(&[
                "--permission-prompts",
                "none",
                "--strict-mcp-config",
                "--tools",
                if read { "Read,Grep,Glob" } else { "" },
            ]);
        }
        Agent::Codex => {
            spec.args(&["exec", "-s", "read-only", "--ignore-user-config"]);
            spec.args(&[
                "--web-search",
                "disabled",
                "--json",
                "--skip-git-repo-check",
            ]);
            spec.args(&["resume", id, "-"]);
        }
        Agent::Pi => {
            let path = session_path
                .as_deref()
                .filter(|p| crate::cli_sessions::pi_matches(p, id))
                .ok_or_else(|| cli_error("Pi session missing or changed. Select it again."))?;
            spec.args(&["-p", "--session"]);
            spec.args.push(path.into());
            spec.args(&["--mode", "json"]);
            if read {
                spec.args(&["--tools", "read,grep,find,ls"]);
            } else {
                spec.args(&["--no-tools"]);
            }
            spec.args(&["--no-mcp", "--no-extensions"]);
        }
        Agent::OpenCode => {
            crate::cli_sessions::export(spawner, &spec, id, cancel)?;
            spec.env
                .push(("OPENCODE_CONFIG_CONTENT".into(), OPENCODE_CONFIG.into()));
            let name = if read { "rtt-readonly" } else { "rtt-notools" };
            spec.args(&[
                "run",
                "--standalone",
                "--agent",
                name,
                "-s",
                id,
                "--format",
                "json",
            ]);
        }
        Agent::Agy => {
            spec.args(&[
                "--conversation",
                id,
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--disable-slash-commands",
                "--settings",
                AGY_READONLY_SETTINGS,
            ]);
        }
    }
    Ok(spec)
}

/// Join text blocks from a Pi or Claude message.
pub(crate) fn content(value: &Value) -> String {
    if let Some(s) = value.as_str() {
        return s.into();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect()
}

#[derive(Default)]
struct Turn {
    preview: String,
    step: String,
    answer: String,
    saw_step_start: bool,
    step_open: bool,
    completed: bool,
    failed: bool,
    last_assistant_result: Option<Result<String, &'static str>>,
}

impl Turn {
    fn event(&mut self, agent: Agent, v: &Value, delta: &mut dyn FnMut(&str)) {
        let field = if agent == Agent::Agy { "event" } else { "type" };
        let text = match (agent, v[field].as_str().unwrap_or_default()) {
            (Agent::Agy, "step_update") if v["step_update"]["step_type"] == "agent_response" => {
                v["step_update"]["text_delta"].as_str()
            }
            (Agent::Agy, "result") => {
                self.failed |= v["result"]["status"] != "SUCCESS";
                self.completed = true;
                self.answer = v["result"]["response"].as_str().unwrap_or_default().into();
                None
            }
            (Agent::Claude, "stream_event") if v["event"]["delta"]["type"] == "text_delta" => {
                v["event"]["delta"]["text"].as_str()
            }
            (Agent::Claude, "result") => {
                self.failed |= v["is_error"] == true || v["subtype"] != "success";
                self.completed = true;
                self.answer = v["result"].as_str().unwrap_or_default().into();
                None
            }
            (Agent::Codex, "item.completed") if v["item"]["type"] == "agent_message" => {
                let text = v["item"]["text"].as_str();
                self.answer = text.unwrap_or_default().into();
                text
            }
            (Agent::Codex, "turn.completed") => {
                self.completed = true;
                None
            }
            (Agent::Pi, "message_update") if v["assistantMessageEvent"]["type"] == "text_delta" => {
                v["assistantMessageEvent"]["delta"].as_str()
            }
            (Agent::Pi, "message_end") if v["message"]["role"] == "assistant" => {
                self.last_assistant_result = Some(match v["message"]["stopReason"].as_str() {
                    Some("error" | "aborted") => Err("Pi failed or aborted the reply."),
                    _ => Ok(content(&v["message"]["content"])),
                });
                None
            }
            (Agent::Pi, "agent_settled") => {
                self.completed = v["aborted"].as_bool() == Some(false);
                None
            }
            (Agent::OpenCode, "step_start") => {
                self.saw_step_start = true;
                self.step_open = true;
                self.step.clear();
                self.answer.clear();
                None
            }
            (Agent::OpenCode, "step_finish") => {
                self.step_open = false;
                self.answer = std::mem::take(&mut self.step);
                None
            }
            (Agent::OpenCode, "text") => {
                let text = v["part"]["text"].as_str();
                self.step.push_str(text.unwrap_or_default());
                text
            }
            (Agent::Codex, "turn.failed")
            | (Agent::Codex | Agent::Claude | Agent::OpenCode, "error") => {
                self.failed = true;
                None
            }
            _ => None,
        };
        if let Some(s) = text {
            self.preview.push_str(s);
            delta(&self.preview);
        }
    }

    fn finish(self, agent: Agent, glossed: bool) -> Result<ReplyOutput, LlmError> {
        let incomplete_opencode = agent == Agent::OpenCode && self.step_open;
        if self.failed || incomplete_opencode || (!self.completed && agent != Agent::OpenCode) {
            return Err(cli_error(&format!(
                "{} did not complete the reply. Check the session.",
                agent.label()
            )));
        }
        let raw = if agent == Agent::OpenCode && !self.saw_step_start && self.answer.is_empty() {
            self.step
        } else if agent == Agent::Pi {
            self.last_assistant_result
                .unwrap_or(Ok(String::new()))
                .map_err(cli_error)?
        } else {
            self.answer
        };
        if raw.trim().is_empty() {
            return Err(LlmError::BadResponse(
                "CLI agent returned empty reply".into(),
            ));
        }
        let lines = raw.lines().filter(|s| !s.trim().is_empty()).count();
        let parsed = if raw.trim_start().starts_with('▶') && lines == if glossed { 8 } else { 4 }
        {
            crate::parse_reply(&raw, glossed)
        } else {
            None
        };
        Ok(ReplyOutput {
            raw,
            parsed,
            usage: Default::default(),
        })
    }
}

/// Routes a snapshotted coach independently of API key availability.
pub struct ReplyRouter {
    api: Arc<LlmSwitch>,
    backend: SharedReplyBackend,
    spawner: Arc<dyn CliProcessSpawner>,
}

impl ReplyRouter {
    /// Use a shared API client, selection and platform process adapter.
    pub fn new(
        api: Arc<LlmSwitch>,
        backend: SharedReplyBackend,
        spawner: Arc<dyn CliProcessSpawner>,
    ) -> Self {
        Self {
            api,
            backend,
            spawner,
        }
    }
}

impl LlmAvailability for ReplyRouter {
    fn available(&self) -> bool {
        self.api.available()
    }
    fn active_reply_backend(&self) -> ReplyBackend {
        self.backend.get()
    }
}

impl ReplySuggester for ReplyRouter {
    fn suggest(
        &self,
        req: &ReplyRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        self.suggest_with_backend(req, &self.backend.get(), on_delta, cancel)
    }

    fn suggest_with_backend(
        &self,
        req: &ReplyRequest,
        target: &ReplyBackend,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<ReplyOutput, LlmError> {
        let ReplyBackend::CliSession {
            agent, tool_mode, ..
        } = target
        else {
            return self.api.suggest(req, on_delta, cancel);
        };
        let spawner = self.spawner.as_ref();
        let spec = turn_spec(target, spawner, cancel)?;
        let mut turn = Turn::default();
        let mut prompt = format_cli_reply_stdin(req, *tool_mode);
        if *agent == Agent::Agy {
            prompt.push_str("Do not search the web.\n");
            let event = serde_json::json!({"event":"user","message":{"content":prompt}});
            prompt = format!("{event}\n");
        }
        run(spawner, &spec, &prompt, cancel, |line| {
            if let Ok(v) = serde_json::from_str(line) {
                turn.event(*agent, &v, on_delta);
            }
        })?;
        turn.finish(*agent, req.conversation != Some(req.gloss))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rtt_core::{Lang, PromptContext};
    use serde_json::json;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::time::Instant;

    #[derive(Clone, Default)]
    struct Input(Arc<Mutex<Vec<u8>>>);
    impl Write for Input {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub(crate) struct Fake {
        input: Input,
        pub specs: Mutex<Vec<SpawnSpec>>,
        output: Mutex<VecDeque<String>>,
    }
    impl Fake {
        pub fn new(lines: impl IntoIterator<Item = String>) -> Self {
            Self {
                input: Input::default(),
                specs: Default::default(),
                output: Mutex::new(lines.into_iter().collect()),
            }
        }
    }
    struct Exited;
    impl ProcessTreeHandle for Exited {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            Ok(Some(ExitStatus::default()))
        }
        fn terminate_tree(&mut self) {}
    }
    impl CliProcessSpawner for Fake {
        fn resolve(&self, name: &str) -> io::Result<SpawnSpec> {
            Ok(SpawnSpec {
                program: name.into(),
                ..Default::default()
            })
        }
        fn spawn_piped(
            &self,
            spec: &SpawnSpec,
        ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
            self.specs.lock().unwrap().push(spec.clone());
            let output = self
                .output
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected child");
            Ok((
                Box::new(Exited),
                SpawnedPipes {
                    stdin: Box::new(self.input.clone()),
                    stdout: Box::new(io::Cursor::new(output)),
                    stderr: Box::new(io::empty()),
                },
            ))
        }
    }

    fn request() -> ReplyRequest {
        ReplyRequest {
            lines: vec!["Ready?".into(), "Yes, please.".into()],
            conversation: Some(Lang::En),
            gloss: Lang::En,
            prompt_context: Some(PromptContext {
                topic: Some("Design".into()),
                ..Default::default()
            }),
        }
    }
    fn backend(agent: Agent, mode: CliToolMode) -> ReplyBackend {
        ReplyBackend::CliSession {
            agent,
            session_id: "id".into(),
            session_path: None,
            cwd: None,
            label: "project".into(),
            tool_mode: mode,
        }
    }
    fn stream(agent: Agent, events: &[Value]) -> (Vec<String>, Result<ReplyOutput, LlmError>) {
        let data = events
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let mut turn = Turn::default();
        let mut previews = Vec::new();
        run(
            &Fake::new([data]),
            &SpawnSpec::default(),
            "",
            &CancelToken::new(),
            |line| {
                turn.event(agent, &serde_json::from_str(line).unwrap(), &mut |s| {
                    previews.push(s.into())
                });
            },
        )
        .unwrap();
        (previews, turn.finish(agent, false))
    }

    #[test]
    fn agy_sends_one_read_only_event_and_uses_only_the_final_result() {
        let update =
            |kind| json!({"event":"step_update","step_update":{"step_type":kind,"text_delta":"a"}});
        let result =
            |status, answer| json!({"event":"result","result":{"status":status,"response":answer}});
        let preview = update("agent_response");
        let fake = Arc::new(Fake::new([format!(
            "{}\n{}\n{}\n{}",
            update("tool"),
            preview,
            preview,
            result("SUCCESS", "final")
        )]));
        let mut req = request();
        req.lines = vec!["-flag\nnext \"line\"".into()];
        let target = backend(Agent::Agy, CliToolMode::ReadOnly);
        let router = ReplyRouter::new(
            LlmSwitch::new(None),
            SharedReplyBackend::new(target),
            fake.clone(),
        );
        let mut deltas = Vec::new();
        let answer = router
            .suggest(
                &req,
                &mut |s| deltas.push(s.to_string()),
                &CancelToken::new(),
            )
            .unwrap();
        assert_eq!(deltas, ["a", "aa"]);
        assert_eq!(answer.raw, "final");
        let input = String::from_utf8(fake.input.0.lock().unwrap().clone()).unwrap();
        assert_eq!(input.lines().count(), 1);
        assert!(input.ends_with('\n'));
        let prompt =
            format_cli_reply_stdin(&req, CliToolMode::ReadOnly) + "Do not search the web.\n";
        assert_eq!(
            serde_json::from_str::<Value>(&input).unwrap(),
            json!({"event":"user","message":{"content":prompt}})
        );
        let spec = fake.specs.lock().unwrap()[0].clone();
        assert_eq!(spec.program, PathBuf::from("agy"));
        assert_eq!(spec.cwd, None);
        assert_eq!(
            spec.args,
            [
                "--conversation",
                "id",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--disable-slash-commands",
                "--settings",
                AGY_READONLY_SETTINGS
            ]
        );
        assert_eq!(
            serde_json::from_str::<Value>(AGY_READONLY_SETTINGS).unwrap(),
            json!({
                "toolPermission":"request-review","permissions":{"deny":["write_file(*)","command(*)","mcp(*)","read_url(*)","execute_url(*)"]}
            })
        );
        for end in [
            result("ERROR", "partial"),
            result("SUCCESS", ""),
            Value::Null,
        ] {
            assert!(stream(Agent::Agy, &[preview.clone(), end]).1.is_err());
        }
        assert!(check_mode(Agent::Agy, CliToolMode::NoTools)
            .unwrap_err()
            .to_string()
            .contains("Antigravity"));
        assert_eq!(
            stderr_hint(&b"Authentication required"[..]),
            Some("Sign in to the selected CLI.")
        );
        assert_eq!(
            stderr_hint(&b"Conversation not found"[..]),
            Some("Session not found. Choose another session.")
        );
    }

    #[test]
    fn claude_preview_is_not_the_final_answer() {
        let preview =
            json!({"type":"stream_event","event":{"delta":{"type":"text_delta","text":"a"}}});
        let result = json!({"type":"result","subtype":"success","is_error":false,"result":"done"});
        let (deltas, out) = stream(Agent::Claude, &[preview.clone(), preview.clone(), result]);
        assert_eq!(deltas, ["a", "aa"]);
        assert_eq!(out.unwrap().raw, "done");
        for end in [
            json!({"type":"result","subtype":"success","is_error":true,"result":"private"}),
            json!({"type":"result","subtype":"error"}),
            Value::Null,
        ] {
            assert!(matches!(
                stream(Agent::Claude, &[preview.clone(), end]).1,
                Err(LlmError::Cli(_))
            ));
        }
    }

    #[test]
    fn codex_keeps_last_message_ignores_config_warnings_and_rejects_failed_turns() {
        let message =
            |s: &str| json!({"type":"item.completed","item":{"type":"agent_message","text":s}});
        let end = json!({"type":"turn.completed"});
        let (deltas, out) = stream(
            Agent::Codex,
            &[
                message("checking"),
                json!({"type":"item.completed","item":{"type":"error","message":"config"}}),
                message("final"),
                end.clone(),
            ],
        );
        assert_eq!(deltas, ["checking", "checkingfinal"]);
        assert_eq!(out.unwrap().raw, "final");
        for event in ["error", "turn.failed"] {
            assert!(matches!(
                stream(
                    Agent::Codex,
                    &[message("partial"), json!({"type":event}), end.clone()]
                )
                .1,
                Err(LlmError::Cli(_))
            ));
        }
        assert!(stream(Agent::Codex, &[message("partial")]).1.is_err());
    }

    #[test]
    fn pi_only_judges_last_attempt_and_requires_explicit_settlement() {
        let fail = json!({"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"private"},"willRetry":true});
        let success = json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"a"},{"type":"thinking","text":"private"},{"type":"text","text":"b"}]}});
        let settle = json!({"type":"agent_settled","aborted":false});
        let (preview, out) = stream(
            Agent::Pi,
            &[
                fail.clone(),
                json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"preview"}}),
                success.clone(),
                settle.clone(),
            ],
        );
        assert_eq!(preview, ["preview"]);
        assert_eq!(out.unwrap().raw, "ab");
        for event in [
            json!({"type":"agent_settled","aborted":true}),
            json!({"type":"agent_settled"}),
            Value::Null,
        ] {
            assert!(stream(Agent::Pi, &[success.clone(), event]).1.is_err());
        }
        for last in [
            fail,
            json!({"type":"message_end","message":{"role":"assistant","stopReason":"aborted"}}),
        ] {
            assert!(matches!(
                stream(Agent::Pi, &[success.clone(), last, settle.clone()]).1,
                Err(LlmError::Cli(_))
            ));
        }
    }

    #[test]
    fn opencode_resets_pre_tool_text_and_rejects_errors() {
        let text = |s: &str| json!({"type":"text","part":{"type":"text","text":s}});
        let mut events = vec![
            json!({"type":"step_start"}),
            text("before"),
            json!({"type":"step_finish"}),
            json!({"type":"step_start"}),
            text("after"),
            text("!"),
            json!({"type":"step_finish"}),
        ];
        let (preview, out) = stream(Agent::OpenCode, &events);
        assert_eq!(preview.last().unwrap(), "beforeafter!");
        assert_eq!(out.unwrap().raw, "after!");
        events.push(json!({"type":"error","error":"private"}));
        assert!(matches!(
            stream(Agent::OpenCode, &events).1,
            Err(LlmError::Cli(_))
        ));
    }

    #[test]
    fn empty_answers_never_promote_previews() {
        for (agent, events) in [
            (
                Agent::Claude,
                vec![json!({"type":"result","subtype":"success","result":" "})],
            ),
            (Agent::Codex, vec![json!({"type":"turn.completed"})]),
            (
                Agent::Pi,
                vec![
                    json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop","content":[]}}),
                    json!({"type":"agent_settled","aborted":false}),
                ],
            ),
            (
                Agent::OpenCode,
                vec![
                    json!({"type":"text","part":{"text":"before"}}),
                    json!({"type":"step_start"}),
                    json!({"type":"step_finish"}),
                ],
            ),
        ] {
            assert_eq!(
                stream(agent, &events).1,
                Err(LlmError::BadResponse(
                    "CLI agent returned empty reply".into()
                ))
            );
        }
    }

    #[test]
    fn only_exact_coach_templates_are_parsed() {
        for (s, glossed, parsed) in [
            (" ▶ Ready?\n\nYes\nMaybe\nNo", false, true),
            (
                "▶ Ready?\n준비?\nYes\n네\nMaybe\n아마\nNo\n아니요",
                true,
                true,
            ),
            ("▶ Ready?\nYes\nMaybe\nNo", true, false),
            ("▶ Ready?\nYes\nMaybe\nNo\nExtra", false, false),
            (
                "Expert advice\nabout the build\nwith details\nand alternatives",
                false,
                false,
            ),
        ] {
            let out = Turn {
                completed: true,
                answer: s.into(),
                ..Default::default()
            }
            .finish(Agent::Claude, glossed)
            .unwrap();
            assert_eq!(out.parsed.is_some(), parsed);
            assert_eq!(out.raw, s);
            assert_eq!(out.usage, rtt_core::Usage::default());
        }
    }

    #[test]
    fn routing_uses_snapshot_even_after_selection_changes() {
        let fake = Arc::new(Fake::new([
            r#"{"type":"result","subtype":"success","result":"answer"}"#.into(),
        ]));
        let shared = SharedReplyBackend::new(backend(Agent::Claude, CliToolMode::NoTools));
        let router = ReplyRouter::new(LlmSwitch::new(None), shared.clone(), fake.clone());
        let snapshot = router.active_reply_backend();
        assert!(snapshot.is_cli() && shared.is_cli());
        assert_eq!(snapshot.short_label("model"), "Claude · project (No tools)");
        assert!(!router.available());
        shared.set(ReplyBackend::Api);
        let cancel = CancelToken::new();
        assert_eq!(router.active_reply_backend(), ReplyBackend::Api);
        assert_eq!(
            router.suggest(&request(), &mut |_| {}, &cancel),
            Err(LlmError::MissingKey)
        );
        assert_eq!(
            router
                .suggest_with_backend(&request(), &snapshot, &mut |_| {}, &cancel)
                .unwrap()
                .raw,
            "answer"
        );
        let specs = fake.specs.lock().unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(
            specs[0].args,
            [
                "-p",
                "--resume",
                "id",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--safe-mode",
                "--permission-prompts",
                "none",
                "--strict-mcp-config",
                "--tools",
                ""
            ]
        );
    }

    #[test]
    fn missing_cwd_and_unresolved_session_fail_before_spawn() {
        let fake = Fake::new([]);
        let mut target = backend(Agent::Claude, CliToolMode::NoTools);
        if let ReplyBackend::CliSession { cwd, .. } = &mut target {
            *cwd = Some(env::current_exe().unwrap());
        }
        assert!(matches!(
            turn_spec(&target, &fake, &CancelToken::new()),
            Err(LlmError::Cli(_))
        ));
        if let ReplyBackend::CliSession {
            cwd, session_id, ..
        } = &mut target
        {
            *cwd = None;
            *session_id = "last".into();
        }
        assert!(matches!(
            turn_spec(&target, &fake, &CancelToken::new()),
            Err(LlmError::Cli(_))
        ));
    }

    #[test]
    fn policies_and_turn_local_stdin() {
        let fake = Fake::new([]);
        let spec = |a, m| turn_spec(&backend(a, m), &fake, &CancelToken::new());
        assert!(spec(Agent::Codex, CliToolMode::NoTools)
            .unwrap_err()
            .to_string()
            .contains("Read-only"));
        assert_eq!(
            spec(Agent::Codex, CliToolMode::ReadOnly).unwrap().args,
            [
                "exec",
                "-s",
                "read-only",
                "--ignore-user-config",
                "--web-search",
                "disabled",
                "--json",
                "--skip-git-repo-check",
                "resume",
                "id",
                "-"
            ]
        );
        let args = spec(Agent::Claude, CliToolMode::ReadOnly).unwrap().args;
        assert!(args.contains(&"--restricted".into()));
        assert_eq!(args.last().unwrap(), "Read,Grep,Glob");
        let mut req = request();
        let prompt = format_cli_reply_stdin(&req, CliToolMode::NoTools);
        assert!(prompt.contains("without calling tools") && prompt.contains("4 lines"));
        assert!(prompt.contains("Topic: Design") && prompt.ends_with("- Ready?\n- Yes, please.\n"));
        req.gloss = Lang::Ko;
        let prompt = format_cli_reply_stdin(&req, CliToolMode::ReadOnly);
        assert!(prompt.contains("8 lines") && prompt.contains("Korean"));
        assert!(!prompt.contains("without calling tools"));
    }

    #[test]
    fn npm_shims_resolve_without_a_shell_and_exe_wins() {
        let root = env::temp_dir().join(format!("rtt-shims-{}", std::process::id()));
        let node = root.join("node_modules").join("tool");
        fs::create_dir_all(&node).unwrap();
        let shim = root.join("test.cmd");
        let resolve = || entrypoint("test", std::slice::from_ref(&root), true);
        fs::write(&shim, "echo unsupported").unwrap();
        assert!(resolve().is_err());
        fs::write(
            &shim,
            r#"endLocal & set PATH=x & "%_prog%"  "%dp0%\node_modules\tool\cli.js" %*"#,
        )
        .unwrap();
        fs::write(node.join("cli.js"), "").unwrap();
        fs::write(root.join("node.exe"), "").unwrap();
        let spec = resolve().unwrap();
        assert_eq!(spec.program, root.join("node.exe"));
        assert_eq!(spec.args, [node.join("cli.js").into_os_string()]);
        fs::write(&shim, r#""%dp0%\node_modules\tool\cli.exe"   %*"#).unwrap();
        fs::write(node.join("cli.exe"), "").unwrap();
        assert_eq!(resolve().unwrap().program, node.join("cli.exe"));
        fs::write(root.join("test.exe"), "").unwrap();
        assert_eq!(resolve().unwrap().program, root.join("test.exe"));
        fs::remove_dir_all(root).unwrap();
    }

    fn child_spec(mode: &str) -> SpawnSpec {
        let mut spec = SpawnSpec {
            program: env::current_exe().unwrap(),
            ..Default::default()
        };
        spec.args(&["--exact", "cli_reply::tests::pipe_child", "--nocapture"]);
        spec.env.push(("RTT_PIPE_TEST_MODE".into(), mode.into()));
        spec
    }

    #[test]
    fn pipe_child() {
        let Ok(mode) = env::var("RTT_PIPE_TEST_MODE") else {
            return;
        };
        if mode == "blocked" {
            thread::sleep(Duration::from_secs(5));
            return;
        }
        eprintln!("warning: {}", "x".repeat(130000));
        eprintln!("private transcript token");
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).unwrap();
        assert_eq!(text, "first\n둘째\n");
        println!("EOF delivered");
        if mode == "error" {
            std::process::exit(1);
        }
    }

    #[test]
    fn real_child_receives_multiline_stdin_and_eof_and_drains_stderr() {
        let mut out = Vec::new();
        for mode in ["success", "error"] {
            let result = run(
                &StdProcessSpawner,
                &child_spec(mode),
                "first\n둘째\n",
                &CancelToken::new(),
                |s| out.push(s.to_owned()),
            );
            if mode == "success" {
                result.unwrap();
            } else {
                let err = result.unwrap_err().to_string();
                assert!(!err.contains("private") && !err.contains('\n') && err.len() <= 200);
            }
        }
        assert_eq!(
            out.iter().filter(|s| s.contains("EOF delivered")).count(),
            2
        );
    }

    #[test]
    fn cancellation_prevents_spawn_and_interrupts_blocked_input() {
        let cancel = CancelToken::new();
        cancel.cancel();
        assert_eq!(
            run(&Fake::new([]), &SpawnSpec::default(), "", &cancel, |_| {}),
            Err(LlmError::Cancelled)
        );
        let cancel = CancelToken::new();
        let signal = cancel.clone();
        let now = Instant::now();
        let fire = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            signal.cancel();
        });
        let result = run(
            &StdProcessSpawner,
            &child_spec("blocked"),
            &"a".repeat(500000),
            &cancel,
            |_| {},
        );
        fire.join().unwrap();
        assert_eq!(result, Err(LlmError::Cancelled));
        assert!(now.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn cancellation_after_stdout_eof_terminates_handle() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Pending(CancelToken, Arc<AtomicBool>);
        impl ProcessTreeHandle for Pending {
            fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
                self.0.cancel();
                Ok(None)
            }
            fn terminate_tree(&mut self) {
                self.1.store(true, Ordering::SeqCst);
            }
        }
        impl CliProcessSpawner for Pending {
            fn spawn_piped(
                &self,
                spec: &SpawnSpec,
            ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
                let (_, pipes) = Fake::new([String::new()]).spawn_piped(spec)?;
                Ok((Box::new(Pending(self.0.clone(), self.1.clone())), pipes))
            }
        }
        let pending = Pending(CancelToken::new(), Arc::default());
        assert_eq!(
            run(&pending, &SpawnSpec::default(), "", &pending.0, |_| {}),
            Err(LlmError::Cancelled)
        );
        assert!(pending.1.load(Ordering::SeqCst));
    }

    #[test]
    fn opencode_rejects_unfinished_step_while_keeping_text_only_streams() {
        let mut unfinished = Turn::default();
        unfinished.event(
            Agent::OpenCode,
            &serde_json::json!({"type": "step_start"}),
            &mut |_| {},
        );
        unfinished.event(
            Agent::OpenCode,
            &serde_json::json!({"type": "text", "part": {"text": "partial"}}),
            &mut |_| {},
        );
        assert!(matches!(
            unfinished.finish(Agent::OpenCode, false),
            Err(LlmError::Cli(_))
        ));

        let mut text_only = Turn::default();
        text_only.event(
            Agent::OpenCode,
            &serde_json::json!({"type": "text", "part": {"text": "plain reply"}}),
            &mut |_| {},
        );
        assert_eq!(
            text_only.finish(Agent::OpenCode, false).unwrap().raw,
            "plain reply"
        );
    }
}

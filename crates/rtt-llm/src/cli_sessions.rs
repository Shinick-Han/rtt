//! Local session metadata and one-shot resolution of CLI reply targets.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rtt_core::{
    CancelToken, CliAgentKind as Agent, CliSessionCandidate as Row, CliSessionLister,
    CliSessionPage, CliToolMode, CoachTab, LlmError, ReplyBackend,
};
use serde_json::Value;

use crate::cli_reply::{
    check_cancel, check_mode, cli_error, content, run, CliProcessSpawner, SpawnSpec,
};

/// A startup selector resolved once before any meeting turns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionSelector {
    /// Exact provider session ID.
    Id(String),
    /// Newest session, optionally within a working directory.
    Last,
}

pub(crate) fn validate_target(id: &str, cwd: Option<&Path>) -> Result<(), LlmError> {
    if id.is_empty() || id == "last" || id.starts_with('-') || id.contains(char::is_whitespace) {
        return Err(cli_error("Choose a concrete CLI session ID."));
    }
    if cwd.is_some_and(|dir| !dir.is_dir()) {
        return Err(cli_error(
            "CLI working directory missing. Select a session again.",
        ));
    }
    Ok(())
}

fn row(agent: Agent, id: &str, cwd: &Path, title: String, updated_ms: u64) -> Row {
    Row {
        agent,
        session_id: id.into(),
        session_path: None,
        cwd: Some(cwd.into()),
        safe_label: cwd
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        title,
        updated_ms,
        stackbite_seat: None,
    }
}

fn json_lines(reader: impl Read) -> impl Iterator<Item = Value> {
    BufReader::new(reader)
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|s| serde_json::from_slice(&s).ok())
}

fn first(reader: &mut impl BufRead) -> Option<Value> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

pub(crate) fn pi_matches(path: &Path, id: &str) -> bool {
    path.is_absolute()
        && path.is_file()
        && File::open(path)
            .ok()
            .and_then(|f| first(&mut BufReader::new(f)))
            .is_some_and(|v| v["type"] == "session" && v["id"] == id)
}

fn user_text(v: &Value) -> Option<String> {
    let msg = &v["message"];
    (msg["role"] == "user")
        .then(|| content(&msg["content"]))
        .filter(|s| !s.is_empty())
}

fn claude(mut f: File, ms: u64) -> Option<Row> {
    let head: Vec<_> = json_lines((&mut f).take(8192)).collect();
    let start = f.metadata().ok()?.len().saturating_sub(65536);
    f.seek(SeekFrom::Start(start)).ok()?;
    let (mut custom, mut ai, mut summary) = (None, None, None);
    let tail: Vec<_> = json_lines(f).collect();
    let meta = head
        .iter()
        .chain(&tail)
        .find(|v| v["sessionId"].is_string() && v["cwd"].is_string())?;
    for v in &tail {
        match v["type"].as_str() {
            Some("custom-title") => custom = v["customTitle"].as_str().map(String::from),
            Some("ai-title") => ai = v["aiTitle"].as_str().map(String::from),
            Some("summary") => summary = v["summary"].as_str().map(String::from),
            _ => {}
        }
    }
    let title = custom
        .or(ai)
        .or(summary)
        .or_else(|| head.iter().find_map(user_text))
        .unwrap_or_default();
    Some(row(
        Agent::Claude,
        meta["sessionId"].as_str()?,
        Path::new(meta["cwd"].as_str()?),
        title,
        ms,
    ))
}

// Codex writes UTC timestamps with variable fractional precision.
fn updated(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return Some(n);
    }
    let s = v
        .as_str()?
        .strip_suffix('Z')
        .or_else(|| v.as_str()?.strip_suffix("+00:00"))?;
    let mut fields = s.split(['-', 'T', ':', '.']);
    let mut next = || fields.next()?.parse::<u64>().ok();
    let (year, month, day, h, m, sec) = (next()?, next()?, next()?, next()?, next()?, next()?);
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || h > 23
        || m > 59
        || sec > 60
    {
        return None;
    }
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let feb = 28 + u64::from(leap(year));
    let months = [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days = (1970..year).map(|y| 365 + u64::from(leap(y))).sum::<u64>()
        + months[..month as usize - 1].iter().sum::<u64>()
        + day
        - 1;
    let frac = format!("{}000", fields.next().unwrap_or_default());
    Some((((days * 24 + h) * 60 + m) * 60 + sec) * 1000 + frac.get(..3)?.parse::<u64>().ok()?)
}

fn walk(dir: &Path, depth: u8, cancel: &CancelToken, visit: &mut impl FnMut(PathBuf)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if cancel.is_cancelled() {
            break;
        }
        let path = entry.path();
        if depth > 0 {
            walk(&path, depth - 1, cancel, visit);
        } else if path.extension().is_some_and(|e| e == "jsonl") && path.is_file() {
            visit(path);
        }
    }
}

fn capture(
    spawner: &dyn CliProcessSpawner,
    mut spec: SpawnSpec,
    args: &[&str],
    cancel: &CancelToken,
) -> Result<Value, LlmError> {
    spec.args(args);
    let mut json = String::new();
    run(spawner, &spec, "", cancel, |s| {
        json.push_str(s);
        json.push('\n');
    })?;
    serde_json::from_str(&json).map_err(|_| cli_error("CLI returned invalid session metadata."))
}

fn open_row(v: &Value) -> Option<Row> {
    let ms = v["time"]["updated"]
        .as_u64()
        .or_else(|| updated(&v["updated"]))
        .unwrap_or_default();
    Some(row(
        Agent::OpenCode,
        v["id"].as_str()?,
        Path::new(v["directory"].as_str()?),
        v["title"].as_str().unwrap_or_default().into(),
        ms,
    ))
}

pub(crate) fn export(
    spawner: &dyn CliProcessSpawner,
    spec: &SpawnSpec,
    id: &str,
    cancel: &CancelToken,
) -> Result<Row, LlmError> {
    let v = capture(
        spawner,
        spec.clone(),
        &["session", "export", "--standalone", id],
        cancel,
    )?;
    open_row(&v["info"])
        .or_else(|| open_row(&v["session"]))
        .or_else(|| open_row(&v))
        .filter(|r| r.session_id == id)
        .ok_or_else(|| cli_error("OpenCode session not found. Select it again."))
}

struct Discovery<'a> {
    home: PathBuf,
    spawner: &'a dyn CliProcessSpawner,
    cancel: &'a CancelToken,
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn normalize_dir(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim(resolved)
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    let a = normalize_dir(a);
    let b = normalize_dir(b);
    #[cfg(windows)]
    {
        let fold = |p: &Path| {
            let mut s = p.to_string_lossy().replace('/', "\\").to_lowercase();
            while s.len() > 3 && s.ends_with('\\') {
                s.pop();
            }
            s
        };
        fold(&a) == fold(&b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

impl<'a> Discovery<'a> {
    fn new(spawner: &'a dyn CliProcessSpawner, cancel: &'a CancelToken) -> Self {
        Self {
            home: env::home_dir().unwrap_or_default(),
            spawner,
            cancel,
        }
    }

    fn opencode(&self, cwd: Option<&Path>) -> Result<SpawnSpec, LlmError> {
        let mut spec = self
            .spawner
            .resolve("opencode")
            .map_err(|_| cli_error("OpenCode is unavailable."))?;
        spec.cwd = cwd.map(PathBuf::from);
        Ok(spec)
    }

    fn scan_opencode(&self, mut spec: SpawnSpec, cwd: Option<&Path>) -> Result<Vec<Row>, LlmError> {
        check_cancel(self.cancel)?;
        spec.cwd = cwd.map(PathBuf::from);
        let args = [
            "session",
            "list",
            "--standalone",
            "--format",
            "json",
            "-n",
            "100000",
        ];
        let list = capture(self.spawner, spec, &args, self.cancel)?;
        Ok(list
            .as_array()
            .ok_or_else(|| cli_error("Invalid OpenCode session list."))?
            .iter()
            .filter_map(open_row)
            .collect())
    }

    fn scan(&self, agent: Agent, cwd: Option<&Path>) -> Result<Vec<Row>, LlmError> {
        check_cancel(self.cancel)?;
        let (root, depth) = match agent {
            Agent::OpenCode => {
                let spec = self.opencode(cwd)?;
                return self.scan_opencode(spec, cwd);
            }
            Agent::Claude => (".claude/projects", 1),
            Agent::Pi => (".pi/agent/sessions", 1),
            Agent::Codex => (".codex/sessions", 3),
            Agent::Agy => return Ok(Vec::new()),
        };
        if !self.home.is_absolute() {
            return Err(cli_error("Cannot find home directory."));
        }
        let mut index = HashMap::new();
        if agent == Agent::Codex {
            if let Ok(f) = File::open(self.home.join(".codex/session_index.jsonl")) {
                for v in json_lines(f) {
                    check_cancel(self.cancel)?;
                    if let Some(id) = v["id"].as_str() {
                        index.insert(id.to_owned(), v);
                    }
                }
            }
        }
        let mut items = Vec::new();
        let read = |p: &Path| -> Option<Row> {
            let f = File::open(p).ok()?;
            let ms = f
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            if agent == Agent::Claude {
                return claude(f, ms);
            }
            let mut reader = BufReader::new(f);
            let header = first(&mut reader)?;
            let meta = match (agent, header["type"].as_str()) {
                (Agent::Codex, Some("session_meta")) => &header["payload"],
                (Agent::Pi, Some("session")) => &header,
                _ => return None,
            };
            let id = meta["id"].as_str()?;
            let mut r = row(
                agent,
                id,
                Path::new(meta["cwd"].as_str()?),
                String::new(),
                ms,
            );
            if agent == Agent::Pi {
                r.session_path = Some(p.into());
                r.title = json_lines(reader)
                    .take_while(|_| !self.cancel.is_cancelled())
                    .find_map(|v| user_text(&v))
                    .unwrap_or_default();
            } else if let Some(v) = index.get(id) {
                r.title = v["thread_name"].as_str().unwrap_or_default().into();
                r.updated_ms = updated(&v["updated_at"]).unwrap_or(ms);
            }
            Some(r)
        };
        walk(&self.home.join(root), depth, self.cancel, &mut |path| {
            if let Some(r) = read(&path) {
                items.push(r);
            }
        });
        check_cancel(self.cancel)?;
        Ok(items)
    }

    fn resolve(
        &self,
        agent: Agent,
        selector: SessionSelector,
        cwd: Option<&Path>,
    ) -> Result<Row, LlmError> {
        check_cancel(self.cancel)?;
        if let SessionSelector::Id(id) = &selector {
            validate_target(id, cwd)?;
            if agent == Agent::OpenCode {
                let spec = self.opencode(cwd)?;
                return export(self.spawner, &spec, id, self.cancel);
            }
        }
        let dir = cwd
            .map(std::path::absolute)
            .transpose()
            .map_err(|_| cli_error("Cannot resolve CLI working directory."))?;
        self.scan(agent, dir.as_deref())?
            .into_iter()
            .filter(|r| match &selector {
                SessionSelector::Id(id) => r.session_id == *id,
                SessionSelector::Last => dir
                    .as_deref()
                    .is_none_or(|d| r.cwd.as_deref().is_some_and(|c| paths_equal(c, d))),
            })
            .max_by_key(|r| r.updated_ms)
            .ok_or_else(|| {
                cli_error(&format!(
                    "No matching {} session. Check the ID or directory.",
                    agent.label()
                ))
            })
    }

    fn target(
        &self,
        agent: Agent,
        selector: SessionSelector,
        cwd_hint: Option<&Path>,
        tool_mode: CliToolMode,
    ) -> Result<ReplyBackend, LlmError> {
        check_mode(agent, tool_mode)?;
        let r = self.resolve(agent, selector, cwd_hint)?;
        validate_target(&r.session_id, r.cwd.as_deref())?;
        Ok(ReplyBackend::CliSession {
            agent,
            session_id: r.session_id,
            session_path: r.session_path,
            cwd: r.cwd,
            label: r.safe_label,
            tool_mode,
        })
    }

    fn list(&self, in_room: bool) -> (Vec<Row>, Vec<String>) {
        let mut problems = Vec::new();
        let mut seats = Vec::new();
        let mut dirs = HashSet::from([env::current_dir().ok()]);
        let room = in_room
            .then(|| self.spawner.resolve("stackbite-room").ok())
            .flatten();
        if let Some(spec) = room {
            let output = capture(
                self.spawner,
                spec,
                &["seats", "--output", "json"],
                self.cancel,
            );
            let v = output.unwrap_or_else(|err| {
                problems.push(err.to_string());
                Value::Null
            });
            for seat in v
                .as_array()
                .or_else(|| v["seats"].as_array())
                .into_iter()
                .flatten()
            {
                if seat["is_alive"] != true {
                    continue;
                }
                let cwd = seat["cwd"].as_str().map(PathBuf::from);
                dirs.insert(cwd.clone());
                let Some(agent) = seat["detected_provider"].as_str().and_then(Agent::parse) else {
                    continue;
                };
                let Some(id) = seat["provider_session_id"]
                    .as_str()
                    .filter(|id| !id.trim().is_empty() && !id.starts_with("room:"))
                else {
                    continue;
                };
                let role = seat["role_title"].as_str().unwrap_or(agent.label());
                seats.push((agent, id.to_owned(), cwd, role.to_owned()));
            }
        }
        let mut rows = HashMap::new();
        let mut scan = |agent, cwd| match self.scan(agent, cwd) {
            Ok(items) => {
                for r in items {
                    rows.insert((agent, r.session_id.clone()), r);
                }
            }
            Err(e) => problems.push(e.to_string()),
        };
        for agent in [Agent::Claude, Agent::Codex, Agent::Pi] {
            scan(agent, None);
        }
        if let Ok(opencode_spec) = self.spawner.resolve("opencode") {
            for dir in &dirs {
                if self.cancel.is_cancelled() {
                    break;
                }
                match self.scan_opencode(opencode_spec.clone(), dir.as_deref()) {
                    Ok(items) => {
                        for r in items {
                            rows.insert((Agent::OpenCode, r.session_id.clone()), r);
                        }
                    }
                    Err(e) => problems.push(e.to_string()),
                }
            }
        }
        for (agent, id, cwd, role) in seats {
            if self.cancel.is_cancelled() {
                break;
            }
            let item = match rows.entry((agent, id.clone())) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    match self.resolve(agent, SessionSelector::Id(id), cwd.as_deref()) {
                        Ok(r) => e.insert(r),
                        Err(err) => {
                            problems.push(err.to_string());
                            continue;
                        }
                    }
                }
            };
            item.safe_label = role.clone();
            item.stackbite_seat = Some(role);
        }
        let mut items: Vec<_> = rows.into_values().collect();
        items.sort_by_key(|r| (r.stackbite_seat.is_none(), Reverse(r.updated_ms)));
        (items, problems)
    }
}

/// Resolve an ID or the newest matching session to a persisted-safe target.
pub fn resolve_cli_session(
    agent: Agent,
    selector: SessionSelector,
    cwd_hint: Option<&Path>,
    tool_mode: CliToolMode,
    spawner: &dyn CliProcessSpawner,
    cancel: &CancelToken,
) -> Result<ReplyBackend, LlmError> {
    Discovery::new(spawner, cancel).target(agent, selector, cwd_hint, tool_mode)
}

/// Discovers local sessions and pins exact live StackBite matches.
pub struct SystemCliSessionLister(Arc<dyn CliProcessSpawner>);

impl SystemCliSessionLister {
    /// Share the platform process spawner with the reply router.
    pub fn new(spawner: Arc<dyn CliProcessSpawner>) -> Self {
        Self(spawner)
    }
}

impl CliSessionLister for SystemCliSessionLister {
    fn list_page(
        &self,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
        cancel: &CancelToken,
    ) -> CliSessionPage {
        let offset = if refresh { 0 } else { offset };
        let (items, problems) = Discovery::new(self.0.as_ref(), cancel).list(
            env::var_os("STACKBITE_ROOM_ID").is_some()
                || env::var_os("STACKBITE_CONTEXT_FILE").is_some(),
        );
        let total = items.len();
        let start = offset.min(total);
        let end = start.saturating_add(limit).min(total);
        CliSessionPage {
            tab,
            offset,
            next_offset: end,
            items: items[start..end].to_vec(),
            total,
            has_more: end < total,
            problems,
            seat_tags: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli_reply::tests::Fake, LlmSwitch, ReplyRouter};
    use rtt_core::{Lang, ReplyRequest, ReplySuggester, SharedReplyBackend};
    use serde_json::json;

    struct Home(PathBuf);
    impl Home {
        fn new(name: &str) -> Self {
            let root = env::temp_dir().join(format!("rtt-cli-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn write(&self, path: &str, lines: &[Value]) -> PathBuf {
            let p = self.0.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(
                &p,
                lines
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .unwrap();
            p
        }
        fn discovery<'a>(&self, spawner: &'a Fake, cancel: &'a CancelToken) -> Discovery<'a> {
            Discovery {
                home: self.0.clone(),
                spawner,
                cancel,
            }
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn request() -> ReplyRequest {
        ReplyRequest {
            lines: vec!["Ready?".into()],
            conversation: None,
            gloss: Lang::Ko,
            prompt_context: None,
        }
    }

    #[test]
    fn claude_tail_recovers_metadata_and_relative_directory_hints() {
        let home = Home::new("long-claude");
        let cwd = env::current_dir().unwrap();
        home.write(".claude/projects/project/long.jsonl", &[
            json!({"type":"user","sessionId":"long","cwd":cwd,"message":{"role":"user","content":"x".repeat(9000)}}),
            json!({"type":"assistant","sessionId":"long","cwd":cwd}),
        ]);
        let fake = Fake::new([]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let item = d
            .resolve(Agent::Claude, SessionSelector::Last, Some(Path::new(".")))
            .unwrap();
        assert_eq!(item.session_id, "long");
    }

    #[test]
    fn claude_uses_metadata_from_head_and_latest_titles_from_tail() {
        let home = Home::new("claude");
        for (id, key, value) in [
            ("a", "ai-title", "aiTitle"),
            ("b", "custom-title", "customTitle"),
            ("c", "summary", "summary"),
        ] {
            home.write(&format!(".claude/projects/project/{id}.jsonl"),&[
                json!({"type":"user","cwd":home.0,"sessionId":id,"message":{"role":"user","content":"private prompt"}}),
                json!({"type":"ai-title","aiTitle":"old"}),
                json!({"type":"tool","data":"x".repeat(80000)}),
                json!({"type":key,value:"metadata title"}),
            ]);
        }
        let fake = Fake::new([]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let items = d.scan(Agent::Claude, None).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items
            .iter()
            .all(|r| r.title == "metadata title" && r.cwd.as_ref() == Some(&home.0)));
        let target = d
            .target(
                Agent::Claude,
                SessionSelector::Id("b".into()),
                None,
                CliToolMode::NoTools,
            )
            .unwrap();
        assert!(
            matches!(&target,ReplyBackend::CliSession{session_id,label,..} if session_id=="b" && label==home.0.file_name().unwrap().to_str().unwrap())
        );
        assert!(!serde_json::to_string(&target)
            .unwrap()
            .contains("metadata title"));
    }

    #[test]
    fn codex_walks_every_header_and_pins_only_exact_live_ids() {
        let home = Home::new("codex");
        let other = home.0.join("other");
        fs::create_dir(&other).unwrap();
        let mut index = Vec::new();
        for i in 0..65 {
            let id = format!("session-{i}");
            let cwd = if i == 64 { &other } else { &home.0 };
            home.write(
                &format!(".codex/sessions/2026/12/01/{i}.jsonl"),
                &[
                    json!({"type":"session_meta","payload":{"id":id,"cwd":cwd}}),
                    json!({"type":"session_meta","payload":{"id":"ignored","cwd":cwd}}),
                ],
            );
            index.push(json!({"id":id,"thread_name":format!("thread {i}"),"updated_at":format!("2026-01-01T00:00:00.{i:03}Z")}));
        }
        home.write(".codex/session_index.jsonl", &index);
        let seats = json!({"seats":[
            {"is_alive":true,"detected_provider":"codex","provider_session_id":"session-0","role_title":"Old","cwd":home.0},
            {"is_alive":true,"detected_provider":"codex","provider_session_id":"session-1","role_title":"Recent","cwd":home.0},
            {"is_alive":true,"detected_provider":"codex","provider_session_id":"missing","role_title":"Wrong","cwd":home.0},
            {"is_alive":true,"detected_provider":"codex","provider_session_id":"room:x","role_title":"Room","cwd":home.0},
            {"is_alive":true,"detected_provider":"codex","role_title":"Anonymous","cwd":home.0},
            {"is_alive":false,"detected_provider":"codex","provider_session_id":"session-64","role_title":"Dead","cwd":home.0}
        ]});
        let fake = Fake::new([seats.to_string(), "[]".into(), "[]".into()]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let (items, problems) = d.list(true);
        assert_eq!(items.len(), 65);
        assert_eq!(problems.len(), 1);
        assert_eq!(items[0].stackbite_seat.as_deref(), Some("Recent"));
        assert_eq!(items[1].safe_label, "Old");
        assert_eq!(items[1].title, "thread 0");
        assert_eq!(items[2].session_id, "session-64");
        assert!(items[2..].iter().all(|r| r.stackbite_seat.is_none()));
        assert_eq!(items[0].updated_ms, 1767225600001);
        assert_eq!(
            fake.specs.lock().unwrap()[0].args,
            ["seats", "--output", "json"]
        );
        for (selector, expected) in [
            (SessionSelector::Last, "session-63"),
            (SessionSelector::Id("session-0".into()), "session-0"),
        ] {
            let target = d
                .target(Agent::Codex, selector, Some(&home.0), CliToolMode::ReadOnly)
                .unwrap();
            assert!(
                matches!(target,ReplyBackend::CliSession{session_id,..} if session_id==expected)
            );
        }
        cancel.cancel();
        assert_eq!(d.scan(Agent::Codex, None), Err(LlmError::Cancelled));
    }

    #[test]
    fn pi_resolves_absolute_path_and_rechecks_header_before_turn() {
        let home = Home::new("pi");
        let path=home.write(".pi/agent/sessions/project/a.jsonl",&[
            json!({"type":"session","id":"original","cwd":home.0}),
            json!({"type":"message","message":{"role":"assistant","content":"ignore"}}),
            json!({"type":"message","message":{"role":"user","content":[{"type":"text","text":"first question"}]}}),
            json!({"type":"message","message":{"role":"user","content":"later"}}),
        ]);
        let success=[json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"answer"}]}}).to_string(),json!({"type":"agent_settled","aborted":false}).to_string()].join("\n");
        let fake = Arc::new(Fake::new([success.clone(), success]));
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let found = d
            .resolve(Agent::Pi, SessionSelector::Last, Some(&home.0))
            .unwrap();
        assert_eq!(found.title, "first question");
        assert_eq!(found.session_path.as_ref(), Some(&path));
        let router = ReplyRouter::new(
            LlmSwitch::new(None),
            SharedReplyBackend::default(),
            fake.clone(),
        );
        for mode in [CliToolMode::NoTools, CliToolMode::ReadOnly] {
            let target = d
                .target(
                    Agent::Pi,
                    SessionSelector::Id("original".into()),
                    None,
                    mode,
                )
                .unwrap();
            assert!(!serde_json::to_string(&target)
                .unwrap()
                .contains("first question"));
            router
                .suggest_with_backend(&request(), &target, &mut |_| {}, &cancel)
                .unwrap();
        }
        {
            let specs = fake.specs.lock().unwrap();
            assert_eq!(
                specs[0].args,
                [
                    "-p",
                    "--session",
                    found.session_path.as_ref().unwrap().to_str().unwrap(),
                    "--mode",
                    "json",
                    "--no-tools",
                    "--no-mcp",
                    "--no-extensions"
                ]
            );
            assert_eq!(
                &specs[1].args[5..],
                [
                    "--tools",
                    "read,grep,find,ls",
                    "--no-mcp",
                    "--no-extensions"
                ]
            );
        }
        let target = d
            .target(Agent::Pi, SessionSelector::Last, None, CliToolMode::NoTools)
            .unwrap();
        fs::write(
            path,
            json!({"type":"session","id":"different","cwd":home.0}).to_string(),
        )
        .unwrap();
        assert!(matches!(
            router.suggest_with_backend(&request(), &target, &mut |_| {}, &cancel),
            Err(LlmError::Cli(_))
        ));
        assert!(d
            .resolve(Agent::Pi, SessionSelector::Id("original".into()), None)
            .is_err());
    }

    #[test]
    fn failed_export_stops_before_opencode_receives_a_turn() {
        let home = Home::new("missing");
        let fake = Arc::new(Fake::new([
            json!({"info":{"id":"different","directory":home.0}}).to_string(),
        ]));
        let target = ReplyBackend::CliSession {
            agent: Agent::OpenCode,
            session_id: "selected".into(),
            session_path: None,
            cwd: Some(home.0.clone()),
            label: "project".into(),
            tool_mode: CliToolMode::NoTools,
        };
        let router = ReplyRouter::new(
            LlmSwitch::new(None),
            SharedReplyBackend::new(target),
            fake.clone(),
        );
        assert!(matches!(
            router.suggest(&request(), &mut |_| {}, &CancelToken::new()),
            Err(LlmError::Cli(_))
        ));
        let specs = fake.specs.lock().unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(
            specs[0].args,
            ["session", "export", "--standalone", "selected"]
        );
    }

    #[test]
    fn opencode_uses_export_for_ids_and_lists_for_last() {
        let home = Home::new("open");
        let entry =
            json!({"id":"selected","directory":home.0,"title":"title","time":{"updated":3}});
        let export = json!({"info":entry}).to_string();
        let list = json!([entry,{"id":"older","directory":home.0,"updated":2}]).to_string();
        let fake = Arc::new(Fake::new([
            export.clone(),
            list,
            export.clone(),
            r#"{"type":"text","part":{"type":"text","text":"done"}}"#.into(),
            export,
        ]));
        let cancel = CancelToken::new();
        let resolve = |selector| {
            resolve_cli_session(
                Agent::OpenCode,
                selector,
                Some(&home.0),
                CliToolMode::ReadOnly,
                fake.as_ref(),
                &cancel,
            )
        };
        let selected = resolve(SessionSelector::Id("selected".into())).unwrap();
        assert_eq!(selected, resolve(SessionSelector::Last).unwrap());
        let router = ReplyRouter::new(
            LlmSwitch::new(None),
            SharedReplyBackend::new(selected),
            fake.clone(),
        );
        assert_eq!(
            router
                .suggest(&request(), &mut |_| {}, &cancel)
                .unwrap()
                .raw,
            "done"
        );
        assert!(resolve(SessionSelector::Id("missing".into())).is_err());
        let specs = fake.specs.lock().unwrap();
        assert_eq!(
            specs[0].args,
            ["session", "export", "--standalone", "selected"]
        );
        assert_eq!(
            specs[1].args,
            [
                "session",
                "list",
                "--standalone",
                "--format",
                "json",
                "-n",
                "100000"
            ]
        );
        assert_eq!(specs[2].args, specs[0].args);
        assert_eq!(
            specs[3].args,
            [
                "run",
                "--standalone",
                "--agent",
                "rtt-readonly",
                "-s",
                "selected",
                "--format",
                "json"
            ]
        );
        assert_eq!(specs[3].env[0].0, "OPENCODE_CONFIG_CONTENT");
        let config: Value = serde_json::from_str(specs[3].env[0].1.to_str().unwrap()).unwrap();
        assert_eq!(
            config["agent"]["rtt-notools"]["permission"],
            json!({"*":"deny"})
        );
        assert_eq!(
            config["agent"]["rtt-readonly"]["permission"]["read"]["*.env.*"],
            "deny"
        );
    }

    #[test]
    fn unindexed_live_opencode_seat_resolves_by_export_and_list_rows_deduplicate() {
        let home = Home::new("seat");
        let seats = json!([{"is_alive":true,"detected_provider":"opencode","provider_session_id":"hidden","role_title":"Role","cwd":home.0}]);
        let list = json!([{"id":"listed","directory":home.0,"updated":15}]);
        let export = json!({"info":{"id":"hidden","directory":home.0,"title":"verified","time":{"updated":1}}});
        let fake = Fake::new([
            seats.to_string(),
            list.to_string(),
            list.to_string(),
            export.to_string(),
        ]);
        let (items, problems) = home.discovery(&fake, &CancelToken::new()).list(true);
        assert!(problems.is_empty());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].session_id, "hidden");
        assert_eq!(items[0].safe_label, "Role");
        assert_eq!(items[0].title, "verified");
        let fake = Fake::new([list.to_string()]);
        assert_eq!(
            home.discovery(&fake, &CancelToken::new())
                .list(false)
                .0
                .len(),
            1
        );
        assert_eq!(fake.specs.lock().unwrap()[0].program, Path::new("opencode"));
    }

    #[test]
    fn last_selector_normalizes_directory_casing_and_verbatim_prefixes() {
        let home = Home::new("path-norm");
        let work = home.0.join("MixedCaseDir");
        fs::create_dir_all(&work).unwrap();
        let canonical_str = fs::canonicalize(&work).unwrap();
        #[cfg(windows)]
        let alt_dir = {
            let s = work.to_string_lossy().to_uppercase();
            PathBuf::from(s)
        };
        #[cfg(not(windows))]
        let alt_dir = canonical_str.clone();

        let list = json!([
            {"id": "old", "directory": work, "updated": 10},
            {"id": "latest-canon", "directory": canonical_str, "updated": 30},
            {"id": "latest-alt", "directory": alt_dir, "updated": 40},
        ]);
        let fake = Fake::new([list.to_string()]);
        let picked = home
            .discovery(&fake, &CancelToken::new())
            .resolve(Agent::OpenCode, SessionSelector::Last, Some(&work))
            .unwrap();
        assert_eq!(picked.session_id, "latest-alt");
    }
}

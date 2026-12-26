//! Local session metadata and one-shot resolution of CLI reply targets.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::UNIX_EPOCH;
use time::{OffsetDateTime, UtcOffset};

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

fn claude(mut f: File, ms: u64, wanted: Option<&HashSet<&str>>) -> Option<Row> {
    let head: Vec<_> = json_lines((&mut f).take(8192)).collect();
    let has_meta = |v: &&Value| v["sessionId"].is_string() && v["cwd"].is_string();
    let meta = head.iter().find(has_meta);
    if let Some(id) = meta.and_then(|v| v["sessionId"].as_str()) {
        if wanted.is_some_and(|ids| !ids.contains(id)) {
            return None;
        }
    }
    let start = f.metadata().ok()?.len().saturating_sub(65536);
    f.seek(SeekFrom::Start(start)).ok()?;
    let (mut custom, mut ai, mut summary) = (None, None, None);
    let tail: Vec<_> = json_lines(f).collect();
    let meta = meta.or_else(|| tail.iter().find(has_meta))?;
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

#[derive(Default)]
struct FileIndex {
    paths: Vec<(PathBuf, u64)>,
    codex_index: HashMap<String, (String, u64)>,
    skipped_dirs: bool,
}

fn walk_dated_with(
    dir: &Path,
    depth: u8,
    root: bool,
    cancel: &CancelToken,
    paths: &mut Vec<(PathBuf, u64)>,
    skipped: &mut bool,
    read_dir: &impl Fn(&Path) -> std::io::Result<fs::ReadDir>,
) -> Result<(), LlmError> {
    let entries = match read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) if root => return Err(cli_error("Cannot read CLI session directory.")),
        Err(_) => {
            *skipped = true;
            return Ok(());
        }
    };
    for entry in entries.flatten() {
        check_cancel(cancel)?;
        let path = entry.path();
        if depth > 0 {
            if fs::metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                walk_dated_with(&path, depth - 1, false, cancel, paths, skipped, read_dir)?;
            }
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_file() {
                let ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .unwrap_or_default()
                    .as_millis();
                paths.push((path, ms as u64));
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct DiscoveryCache {
    file_index: HashMap<Agent, Arc<FileIndex>>,
    agy_rows: Option<Arc<Vec<Row>>>,
    opencode_rows: Option<Arc<Vec<Row>>>,
    seat_rows: Option<Arc<Vec<Row>>>,
    alive_cwds: Option<Vec<PathBuf>>,
    seat_tags: HashMap<(Agent, String), String>,
}

struct Seat {
    id: String,
    cwd: Option<PathBuf>,
    role: String,
}

#[derive(Default)]
struct Seats {
    alive_cwds: Vec<PathBuf>,
    exact: HashMap<Agent, Vec<Seat>>,
}

fn parse_seats(entries: &[Value], key: Option<&str>, conversation: Option<&str>) -> Seats {
    let mut seats = Seats::default();
    for seat in entries.iter().filter(|s| s["is_alive"] == true) {
        let cwd = seat["cwd"].as_str().map(PathBuf::from);
        seats.alive_cwds.extend(cwd.clone());
        let Some(agent) = seat["detected_provider"].as_str().and_then(Agent::parse) else {
            continue;
        };
        let id = match &seat["provider_session_id"] {
            Value::String(id) if !id.is_empty() => id.as_str(),
            v if (v.is_null() || v == "")
                && agent == Agent::Agy
                && key.is_some_and(|k| !k.trim().is_empty() && seat["seat_key"] == k) =>
            {
                conversation.unwrap_or_default()
            }
            _ => continue,
        };
        if id.starts_with("room:") || validate_target(id, None).is_err() {
            continue;
        }
        seats.exact.entry(agent).or_default().push(Seat {
            id: id.into(),
            cwd,
            role: seat["role_title"].as_str().unwrap_or(agent.label()).into(),
        });
    }
    seats
}

fn local_offset(dt: OffsetDateTime) -> UtcOffset {
    UtcOffset::local_offset_at(dt)
        .or_else(|_| UtcOffset::current_local_offset())
        .unwrap_or(UtcOffset::UTC)
}

fn parse_agy(
    output: &str,
    offset_at: impl Fn(OffsetDateTime) -> UtcOffset,
) -> Result<Vec<(bool, Row)>, LlmError> {
    let re = regex::Regex::new(
        r"^(\S+)\s+(?:[0-9.]+\s+\S+)\s+(\d{4}-\d{2}-\d{2})\s+(\d{2}:\d{2})\s+(\S+)\s+(.*)$",
    )
    .map_err(|_| cli_error("Invalid Antigravity session format."))?;
    Ok(output
        .lines()
        .rev()
        .filter_map(|line| {
            let c = re.captures(line)?;
            let id = &c[1];
            validate_target(id, None).ok()?;
            let mut parts = c[2].split('-').chain(c[3].split(':'));
            let year = parts.next()?.parse().ok()?;
            let mut next = || parts.next()?.parse::<u8>().ok();
            let date =
                time::Date::from_calendar_date(year, next()?.try_into().ok()?, next()?).ok()?;
            let local = date.with_hms(next()?, next()?, 0).ok()?;
            // Refine the UTC estimate before checking the offset near a DST change.
            let approx = local.assume_offset(offset_at(local.assume_utc()));
            let ms = local.assume_offset(offset_at(approx)).unix_timestamp() * 1000;
            let title = match c[5].trim() {
                "(untitled)" | "-" => "",
                s => s,
            };
            Some((
                &c[4] == "active",
                Row {
                    agent: Agent::Agy,
                    session_id: id.into(),
                    session_path: None,
                    cwd: None,
                    safe_label: id.chars().take(8).collect(),
                    title: title.into(),
                    updated_ms: ms.try_into().ok()?,
                    stackbite_seat: None,
                },
            ))
        })
        .collect())
}

const OPENCODE_INITIAL_LIMIT: usize = 1_000;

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
    cache: &'a Mutex<DiscoveryCache>,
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

fn dir_key(path: &Path) -> PathBuf {
    let path = normalize_dir(path);
    #[cfg(windows)]
    {
        let mut s = path.to_string_lossy().replace('/', "\\").to_lowercase();
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        PathBuf::from(s)
    }
    #[cfg(not(windows))]
    path
}

impl<'a> Discovery<'a> {
    fn new(
        spawner: &'a dyn CliProcessSpawner,
        cancel: &'a CancelToken,
        cache: &'a Mutex<DiscoveryCache>,
    ) -> Self {
        Self {
            cache,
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

    fn cache(&self) -> MutexGuard<'_, DiscoveryCache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn scan_opencode(&self, cwd: Option<&Path>) -> Result<Vec<Row>, LlmError> {
        let spec = self.opencode(cwd)?;
        let mut n = OPENCODE_INITIAL_LIMIT;
        loop {
            let args = [
                "session",
                "list",
                "--standalone",
                "--format",
                "json",
                "-n",
                &n.to_string(),
            ];
            let list = capture(self.spawner, spec.clone(), &args, self.cancel)?;
            let raw = list
                .as_array()
                .ok_or_else(|| cli_error("Invalid OpenCode session list."))?;
            if raw.len() < n {
                return Ok(raw.iter().filter_map(open_row).collect());
            }
            n = n.saturating_mul(2);
        }
    }

    fn agy(&self, picker: bool) -> Result<Vec<Row>, LlmError> {
        let mut spec = self
            .spawner
            .resolve("agy")
            .map_err(|_| cli_error("Antigravity is unavailable."))?;
        spec.args(&["conversations", "list", "--sort", "age", "--limit", "0"]);
        let mut output = String::new();
        run(self.spawner, &spec, "", self.cancel, |line| {
            output.push_str(line);
            output.push('\n');
        })?;
        let mut rows = parse_agy(&output, local_offset)?;
        if picker {
            rows.sort_by_key(|(active, r)| (!active, Reverse(r.updated_ms)));
        }
        Ok(rows.into_iter().map(|(_, r)| r).collect())
    }

    fn index(&self, agent: Agent) -> Result<FileIndex, LlmError> {
        self.index_with(agent, &|p| fs::read_dir(p))
    }

    fn index_with(
        &self,
        agent: Agent,
        read_dir: &impl Fn(&Path) -> std::io::Result<fs::ReadDir>,
    ) -> Result<FileIndex, LlmError> {
        check_cancel(self.cancel)?;
        let (root, depth) = match agent {
            Agent::Claude => (".claude/projects", 1),
            Agent::Pi => (".pi/agent/sessions", 1),
            Agent::Codex => (".codex/sessions", 3),
            _ => return Err(cli_error("Expected a file-based CLI.")),
        };
        if !self.home.is_absolute() {
            return Err(cli_error("Cannot find home directory."));
        }
        let mut index = FileIndex::default();
        walk_dated_with(
            &self.home.join(root),
            depth,
            true,
            self.cancel,
            &mut index.paths,
            &mut index.skipped_dirs,
            read_dir,
        )?;
        index.paths.sort_by_key(|(_, ms)| Reverse(*ms));
        if agent == Agent::Codex {
            if let Ok(f) = File::open(self.home.join(".codex/session_index.jsonl")) {
                for v in json_lines(f) {
                    check_cancel(self.cancel)?;
                    if let Some(id) = v["id"].as_str() {
                        index.codex_index.insert(
                            id.to_owned(),
                            (
                                v["thread_name"].as_str().unwrap_or_default().into(),
                                updated(&v["updated_at"]).unwrap_or_default(),
                            ),
                        );
                    }
                }
            }
        }
        check_cancel(self.cancel)?;
        Ok(index)
    }

    fn file_row(
        &self,
        agent: Agent,
        index: &FileIndex,
        (p, ms): &(PathBuf, u64),
        wanted: Option<&HashSet<&str>>,
    ) -> Option<Row> {
        let f = File::open(p).ok()?;
        let ms = *ms;
        if agent == Agent::Claude {
            return claude(f, ms, wanted);
        }
        let mut reader = BufReader::new(f);
        let header = first(&mut reader)?;
        let meta = match (agent, header["type"].as_str()) {
            (Agent::Codex, Some("session_meta")) => &header["payload"],
            (Agent::Pi, Some("session")) => &header,
            _ => return None,
        };
        let id = meta["id"].as_str()?;
        if wanted.is_some_and(|ids| !ids.contains(id)) {
            return None;
        }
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
        } else if let Some((title, updated)) = index.codex_index.get(id) {
            r.title.clone_from(title);
            if *updated != 0 {
                r.updated_ms = *updated;
            }
        }
        Some(r)
    }

    // File names only prioritize reads. A header must confirm each requested ID.
    fn files(&self, agent: Agent, mut wanted: HashSet<&str>) -> Result<Vec<Row>, LlmError> {
        let index = self.index(agent)?;
        let all = wanted.is_empty();
        let (matches, rest): (Vec<_>, Vec<_>) = index.paths.iter().partition(|(p, _)| {
            p.file_stem().and_then(|s| s.to_str()).is_some_and(|stem| {
                wanted.iter().any(|id| {
                    stem.strip_suffix(id)
                        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['-', '_']))
                })
            })
        });
        let mut rows = Vec::new();
        for path in matches.into_iter().chain(rest) {
            check_cancel(self.cancel)?;
            if let Some(r) = self.file_row(agent, &index, path, (!all).then_some(&wanted)) {
                if all || wanted.remove(r.session_id.as_str()) {
                    rows.push(r);
                    if !all && wanted.is_empty() {
                        break;
                    }
                }
            }
        }
        check_cancel(self.cancel)?;
        Ok(rows)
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
        let found = if agent == Agent::Agy {
            if selector == SessionSelector::Last && cwd.is_some() {
                return Err(cli_error("Antigravity sessions do not expose working directories. Pass --reply-session <id> or omit --reply-cwd."));
            }
            self.agy(false)?
                .into_iter()
                .find(|r| match &selector {
                    SessionSelector::Last => true,
                    SessionSelector::Id(id) => r.session_id == *id,
                })
                .map(|mut r| {
                    r.cwd = dir;
                    r
                })
        } else if let SessionSelector::Id(id) = &selector {
            self.files(agent, HashSet::from([id.as_str()]))?.pop()
        } else {
            let rows = if agent == Agent::OpenCode {
                self.scan_opencode(dir.as_deref())?
            } else {
                self.files(agent, HashSet::new())?
            };
            let key = dir.as_deref().map(dir_key);
            rows.into_iter()
                .filter(|r| key.is_none() || r.cwd.as_deref().map(dir_key) == key)
                .max_by_key(|r| r.updated_ms)
        };
        found.ok_or_else(|| {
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

    fn collect_stackbite_seats(&self) -> Result<Seats, LlmError> {
        let spec = self
            .spawner
            .resolve("stackbite-room")
            .map_err(|_| cli_error("StackBite is unavailable."))?;
        let v = capture(
            self.spawner,
            spec,
            &["seats", "--output", "json"],
            self.cancel,
        )?;
        let entries = v
            .as_array()
            .or_else(|| v["seats"].as_array())
            .ok_or_else(|| cli_error("Invalid StackBite seat list."))?;
        Ok(parse_seats(
            entries,
            env::var("STACKBITE_SEAT_KEY").ok().as_deref(),
            env::var("ANTIGRAVITY_CONVERSATION_ID").ok().as_deref(),
        ))
    }

    fn agy_seats(&self, seats: &[Seat]) -> Result<Arc<Vec<Row>>, LlmError> {
        let cached = self.cache().agy_rows.clone();
        if let Some(rows) = cached {
            if seats
                .iter()
                .all(|s| rows.iter().any(|r| r.session_id == s.id))
            {
                return Ok(rows);
            }
            // New seats must not move the Agy tab's existing cursor.
            return self.agy(false).map(Arc::new);
        }
        let rows = Arc::new(self.agy(true)?);
        check_cancel(self.cancel)?;
        self.cache().agy_rows.get_or_insert(rows.clone());
        Ok(rows)
    }

    fn resolve_seats(
        &self,
        (agent, seats): (Agent, Vec<Seat>),
    ) -> Result<(Vec<Row>, Vec<String>), LlmError> {
        let lookup = match agent {
            Agent::Agy => self.agy_seats(&seats)?,
            Agent::OpenCode => Arc::default(),
            _ => Arc::new(self.files(agent, seats.iter().map(|s| s.id.as_str()).collect())?),
        };
        let mut rows = Vec::new();
        let mut problems = Vec::new();
        for seat in seats {
            check_cancel(self.cancel)?;
            let found = if agent == Agent::OpenCode {
                self.resolve(agent, SessionSelector::Id(seat.id), seat.cwd.as_deref())
            } else {
                lookup
                    .iter()
                    .find(|r| r.session_id == seat.id)
                    .cloned()
                    .ok_or_else(|| cli_error(&format!("{} session not found.", agent.label())))
            };
            match found {
                Ok(mut r) => {
                    r.safe_label.clone_from(&seat.role);
                    r.stackbite_seat = Some(seat.role);
                    r.cwd = seat.cwd.or(r.cwd);
                    rows.push(r);
                }
                Err(e) => problems.push(e.to_string()),
            }
        }
        Ok((rows, problems))
    }

    fn load_rows(
        &self,
        page: &mut CliSessionPage,
        in_room: bool,
        refresh: bool,
    ) -> Result<Option<Arc<Vec<Row>>>, LlmError> {
        if !refresh {
            let cache = self.cache();
            let snapshot = match page.tab {
                CoachTab::Seats => &cache.seat_rows,
                CoachTab::Agy => &cache.agy_rows,
                _ => &cache.opencode_rows,
            };
            if snapshot.is_some() {
                return Ok(snapshot.clone());
            }
        }
        if page.tab == CoachTab::Agy {
            let fresh = Arc::new(self.agy(true)?);
            check_cancel(self.cancel)?;
            self.cache().agy_rows = Some(fresh.clone());
            return Ok(Some(fresh));
        }
        let mut tags = HashMap::new();
        let mut dirs = self.cache().alive_cwds.clone();
        let mut dirs_refreshed = false;
        let mut rows = match page.tab {
            CoachTab::Seats => {
                let seats = self.collect_stackbite_seats()?;
                dirs = Some(seats.alive_cwds);
                dirs_refreshed = true;
                for (&agent, group) in &seats.exact {
                    for seat in group {
                        tags.insert((agent, seat.id.clone()), seat.role.clone());
                    }
                }
                parallel(
                    seats.exact,
                    |group| self.resolve_seats(group),
                    &mut page.problems,
                )
            }
            _ => {
                if in_room && (dirs.is_none() || refresh) {
                    match self.collect_stackbite_seats() {
                        Ok(seats) => {
                            dirs = Some(seats.alive_cwds);
                            dirs_refreshed = true;
                        }
                        Err(e) => page.problems.push(e.to_string()),
                    }
                }
                let mut keys = HashSet::new();
                let unique = env::current_dir()
                    .into_iter()
                    .chain(dirs.iter().flatten().cloned())
                    .filter(|d| keys.insert(dir_key(d)));
                parallel(
                    unique,
                    |dir| Ok((self.scan_opencode(Some(&dir))?, Vec::new())),
                    &mut page.problems,
                )
            }
        };
        rows.sort_by_key(|r| Reverse(r.updated_ms));
        if page.tab == CoachTab::OpenCode {
            let mut ids = HashSet::new();
            rows.retain(|r| ids.insert(r.session_id.clone()));
        }
        check_cancel(self.cancel)?;
        let mut cache = self.cache();
        if dirs_refreshed {
            cache.alive_cwds = dirs.clone();
        }
        if page.tab == CoachTab::Seats {
            cache.seat_tags = tags;
        }
        if rows.is_empty() && !page.problems.is_empty() {
            return Ok(None);
        }
        let rows = Arc::new(rows);
        cache.alive_cwds = dirs;
        if page.tab == CoachTab::Seats {
            cache.seat_rows = Some(rows.clone());
        } else {
            cache.opencode_rows = Some(rows.clone());
        }
        Ok(Some(rows))
    }

    fn fill_files(
        &self,
        agent: Agent,
        page: &mut CliSessionPage,
        limit: usize,
        refresh: bool,
        read_dir: &impl Fn(&Path) -> std::io::Result<fs::ReadDir>,
    ) -> Result<(), LlmError> {
        let cached = self.cache().file_index.get(&agent).cloned();
        let had_cached = cached.is_some();
        let rebuild = refresh || !had_cached;
        let index = match cached {
            Some(index) if !refresh => index,
            _ => Arc::new(self.index_with(agent, read_dir)?),
        };
        page.total = index.paths.len();
        if index.skipped_dirs && page.offset == 0 {
            page.problems
                .push("Some CLI session directories could not be read.".into());
        }
        page.next_offset = page.offset.min(page.total);
        for path in &index.paths[page.next_offset..] {
            if page.items.len() == limit {
                break;
            }
            check_cancel(self.cancel)?;
            page.next_offset += 1;
            page.items.extend(self.file_row(agent, &index, path, None));
        }
        check_cancel(self.cancel)?;
        let preserve_cached =
            had_cached && page.offset == 0 && page.items.is_empty() && !page.problems.is_empty();
        if rebuild && !preserve_cached {
            self.cache().file_index.insert(agent, index);
        }
        Ok(())
    }

    fn fill(
        &self,
        page: &mut CliSessionPage,
        limit: usize,
        refresh: bool,
        in_room: bool,
    ) -> Result<(), LlmError> {
        check_cancel(self.cancel)?;
        let tab = page.tab;
        if let Some(agent @ (Agent::Claude | Agent::Codex | Agent::Pi)) = tab.agent() {
            self.fill_files(agent, page, limit, refresh, &|p| fs::read_dir(p))?;
        } else {
            let rows = self.load_rows(page, in_room, refresh)?;
            if tab == CoachTab::Seats && page.offset == 0 {
                page.seat_tags = Some(
                    self.cache()
                        .seat_tags
                        .iter()
                        .map(|((a, id), role)| (*a, id.clone(), role.clone()))
                        .collect(),
                );
            }
            if let Some(rows) = rows {
                page.total = rows.len();
                let start = page.offset.min(page.total);
                page.next_offset = start.saturating_add(limit).min(page.total);
                page.items = rows[start..page.next_offset].to_vec();
            }
        }
        if tab != CoachTab::Seats {
            let cache = self.cache();
            for r in &mut page.items {
                r.stackbite_seat = cache
                    .seat_tags
                    .get(&(r.agent, r.session_id.clone()))
                    .cloned();
            }
        }
        page.has_more = page.next_offset < page.total;
        Ok(())
    }

    fn page(
        &self,
        tab: CoachTab,
        offset: usize,
        limit: usize,
        refresh: bool,
        in_room: bool,
    ) -> CliSessionPage {
        let mut page = CliSessionPage {
            tab,
            offset: if refresh { 0 } else { offset },
            next_offset: 0,
            items: Vec::new(),
            total: 0,
            has_more: false,
            problems: Vec::new(),
            seat_tags: None,
        };
        if tab == CoachTab::Seats && !in_room {
            page.seat_tags = Some(Vec::new());
        } else if let Err(e) = self.fill(&mut page, limit, refresh, in_room) {
            page.items.clear();
            page.problems.push(e.to_string());
        }
        page
    }
}

fn parallel<T: Send>(
    jobs: impl IntoIterator<Item = T>,
    query: impl Fn(T) -> Result<(Vec<Row>, Vec<String>), LlmError> + Sync,
    problems: &mut Vec<String>,
) -> Vec<Row> {
    thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .into_iter()
            .map(|job| scope.spawn(|| query(job)))
            .collect();
        let mut rows = Vec::new();
        for h in handles {
            match h
                .join()
                .unwrap_or_else(|_| Err(cli_error("Session lookup failed.")))
            {
                Ok((items, errors)) => {
                    rows.extend(items);
                    problems.extend(errors);
                }
                Err(e) => problems.push(e.to_string()),
            }
        }
        rows
    })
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
    Discovery::new(spawner, cancel, &Mutex::default()).target(agent, selector, cwd_hint, tool_mode)
}

/// Discovers local sessions and pins exact live StackBite matches.
pub struct SystemCliSessionLister(Arc<dyn CliProcessSpawner>, Mutex<DiscoveryCache>);

impl SystemCliSessionLister {
    /// Share the platform process spawner with the reply router.
    pub fn new(spawner: Arc<dyn CliProcessSpawner>) -> Self {
        Self(spawner, Mutex::default())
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
        let in_room = env::var_os("STACKBITE_ROOM_ID").is_some()
            || env::var_os("STACKBITE_CONTEXT_FILE").is_some();
        Discovery::new(self.0.as_ref(), cancel, &self.1).page(tab, offset, limit, refresh, in_room)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli_reply::tests::Fake, LlmSwitch, ReplyRouter};
    use rtt_core::{Lang, ReplyRequest, ReplySuggester, SharedReplyBackend};
    use serde_json::json;

    struct Home(PathBuf, Mutex<DiscoveryCache>);
    impl Home {
        fn new(name: &str) -> Self {
            let root = env::temp_dir().join(format!("rtt-cli-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root, Mutex::default())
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
        fn discovery<'a>(&'a self, spawner: &'a Fake, cancel: &'a CancelToken) -> Discovery<'a> {
            Discovery {
                home: self.0.clone(),
                cache: &self.1,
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
        let items = d.page(CoachTab::Claude, 0, 25, false, true).items;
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
        let fake = Fake::new([seats.to_string()]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let page = d.page(CoachTab::Seats, 0, 1, false, true);
        assert_eq!(page.total, 2);
        assert_eq!(page.problems.len(), 1);
        assert_eq!(page.seat_tags.unwrap().len(), 3);
        assert!(page.has_more);
        let second = d.page(CoachTab::Seats, page.next_offset, 1, false, true);
        assert!(second.seat_tags.is_none());
        assert!(!second.has_more);
        let items: Vec<_> = page.items.into_iter().chain(second.items).collect();
        assert_eq!(items[0].stackbite_seat.as_deref(), Some("Recent"));
        assert_eq!(items[1].safe_label, "Old");
        assert_eq!(items[1].title, "thread 0");
        assert_eq!(items[0].updated_ms, 1767225600001);
        assert_eq!(
            fake.specs.lock().unwrap()[0].args,
            ["seats", "--output", "json"]
        );
        let bad = home.write(".codex/sessions/2026/12/01/bad.jsonl", &[Value::Null]);
        File::options()
            .write(true)
            .open(bad)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        let mut collected = Vec::new();
        let mut offset = 0;
        for (next, count) in [(26, 25), (51, 25), (66, 15)] {
            let page = d.page(CoachTab::Codex, offset, 25, false, true);
            assert_eq!(page.total, 66);
            assert_eq!(page.items.len(), count);
            assert_eq!(page.next_offset, next);
            assert_eq!(page.has_more, next < 66);
            collected.extend(page.items);
            if offset == 0 {
                home.write(
                    ".codex/sessions/2026/12/01/extra.jsonl",
                    &[json!({"type":"session_meta","payload":{"id":"new","cwd":other}})],
                );
            }
            offset = next;
        }
        let by_id: HashMap<_, _> = collected
            .iter()
            .map(|r| (r.session_id.as_str(), r))
            .collect();
        assert_eq!(by_id.len(), 65);
        for i in 0..65 {
            let item = by_id[format!("session-{i}").as_str()];
            let expected = match i {
                0 => Some("Old"),
                1 => Some("Recent"),
                _ => None,
            };
            assert_eq!(item.stackbite_seat.as_deref(), expected);
            assert_eq!(
                item.safe_label,
                item.cwd
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
            );
        }
        assert_eq!(
            collected
                .iter()
                .max_by_key(|r| r.updated_ms)
                .unwrap()
                .session_id,
            "session-64"
        );
        let end = d.page(CoachTab::Codex, usize::MAX, 25, false, true);
        assert_eq!((end.next_offset, end.total), (66, 66));
        assert!(end.items.is_empty() && !end.has_more);
        let refreshed = d.page(CoachTab::Codex, 50, 25, true, true);
        assert_eq!(
            (refreshed.offset, refreshed.next_offset, refreshed.total),
            (0, 26, 67)
        );
        assert_eq!(fake.specs.lock().unwrap().len(), 1);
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
        assert_eq!(
            d.index(Agent::Codex).map(|i| i.paths),
            Err(LlmError::Cancelled)
        );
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
                "1000"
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
            export.to_string(),
            list.to_string(),
            list.to_string(),
        ]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let page = d.page(CoachTab::Seats, 0, 25, false, true);
        assert!(page.problems.is_empty());
        assert_eq!(fake.specs.lock().unwrap().len(), 2);
        let items = page.items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].session_id, "hidden");
        assert_eq!(items[0].safe_label, "Role");
        assert_eq!(items[0].title, "verified");
        let open = d.page(CoachTab::OpenCode, 0, 25, false, true);
        assert_eq!(open.items.len(), 1);
        assert_eq!(open.items[0].session_id, "listed");
        assert_eq!(fake.specs.lock().unwrap().len(), 4);
        let fake = Fake::new([list.to_string()]);
        let home = Home::new("no-room");
        let empty = home
            .discovery(&fake, &cancel)
            .page(CoachTab::Seats, 0, 25, false, false);
        assert!(empty.items.is_empty());
        assert_eq!(empty.seat_tags, Some(vec![]));
        assert!(fake.specs.lock().unwrap().is_empty());
        assert_eq!(
            home.discovery(&fake, &CancelToken::new())
                .page(CoachTab::OpenCode, 0, 25, false, false)
                .items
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

    const AGY: &str = "ID SIZE MODIFIED STATUS TITLE\n\
        abcdefgh-1  1.2 MB  2026-01-01 00:00 active Private title\n\
        abcdefgh-2  12 KB  2026-07-01 00:00 idle (untitled)\n\
        abcdefgh-3  8 B  2026-07-01 00:00 idle -\n\
        invalid 2 B 2026-13-44 19:01 active ignore\n";

    #[test]
    fn agy_uses_calendar_offset_and_original_order_for_last() {
        let rows = parse_agy(AGY, |dt| {
            let hours = if dt.month() == time::Month::July {
                -4
            } else {
                -5
            };
            UtcOffset::from_hms(hours, 0, 0).unwrap()
        })
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0].1.updated_ms,
            updated(&json!("2026-07-01T04:00:00Z")).unwrap()
        );
        assert_eq!(
            rows[2].1.updated_ms,
            updated(&json!("2026-01-01T05:00:00Z")).unwrap()
        );
        let home = Home::new("agy");
        let fake = Fake::new([AGY.into(), AGY.into(), AGY.into()]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let page = d.page(CoachTab::Agy, 0, 25, false, true);
        let ids: Vec<_> = page.items.iter().map(|r| r.session_id.as_str()).collect();
        assert_eq!(ids, ["abcdefgh-1", "abcdefgh-3", "abcdefgh-2"]);
        assert!(page
            .items
            .iter()
            .all(|r| r.safe_label == "abcdefgh" && r.cwd.is_none()));
        assert_eq!(page.items[0].title, "Private title");
        assert!(page.items[1..].iter().all(|r| r.title.is_empty()));
        let latest = d.resolve(Agent::Agy, SessionSelector::Last, None).unwrap();
        assert_eq!(latest.session_id, "abcdefgh-3");
        let err = d
            .resolve(Agent::Agy, SessionSelector::Last, Some(&home.0))
            .unwrap_err();
        assert!(err.to_string().contains("omit --reply-cwd"));
        let exact = d
            .target(
                Agent::Agy,
                SessionSelector::Id("abcdefgh-1".into()),
                Some(&home.0),
                CliToolMode::ReadOnly,
            )
            .unwrap();
        assert!(
            matches!(exact,ReplyBackend::CliSession{label,cwd:Some(dir),..} if label=="abcdefgh" && dir==home.0)
        );
        for spec in fake.specs.lock().unwrap().iter() {
            assert_eq!(
                spec.args,
                ["conversations", "list", "--sort", "age", "--limit", "0"]
            );
        }
    }

    #[test]
    fn manual_shell_uses_only_its_own_underspecified_agy_seat() {
        let seat = json!({"is_alive":true,"detected_provider":"agy","seat_key":"mine","provider_session_id":null});
        let parse = |s: Value, key, id| parse_seats(&[s], key, id).exact;
        for key in [None, Some(""), Some("other")] {
            assert!(parse(seat.clone(), key, Some("id")).is_empty());
        }
        for id in [
            None,
            Some(""),
            Some("room:x"),
            Some("-x"),
            Some("last"),
            Some("a b"),
        ] {
            assert!(parse(seat.clone(), Some("mine"), id).is_empty());
        }
        let parse_own = |s| parse(s, Some("mine"), Some("id"));
        assert_eq!(parse_own(seat.clone())[&Agent::Agy][0].id, "id");
        for (field, v) in [
            ("seat_key", json!("")),
            ("seat_key", Value::Null),
            ("detected_provider", json!("codex")),
            ("provider_session_id", json!("room:invalid")),
            ("provider_session_id", json!("-invalid")),
        ] {
            let mut changed = seat.clone();
            changed[field] = v;
            assert!(parse_own(changed).is_empty());
        }
        let mut empty = seat;
        empty["seat_key"] = json!("");
        assert!(parse(empty, Some(""), Some("id")).is_empty());
    }

    #[test]
    fn seats_seed_then_preserve_agy_pages_and_survive_failed_refresh() {
        let home = Home::new("agy-cache");
        let seats = |id| {
            json!([{"is_alive":true,"detected_provider":"agy","provider_session_id":id,"role_title":"Role","cwd":home.0}]).to_string()
        };
        let fake = Fake::new([
            seats("abcdefgh-1"),
            AGY.into(),
            seats("abcdefgh-1"),
            seats("new"),
            format!("{AGY}new 3 B 2026-08-01 12:00 active New title"),
            "invalid".into(),
        ]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let first = d.page(CoachTab::Seats, 0, 1, false, true);
        assert_eq!(first.items[0].safe_label, "Role");
        assert_eq!(first.items[0].cwd.as_ref(), Some(&home.0));
        let agy = d.page(CoachTab::Agy, 0, 1, false, true);
        assert_eq!(agy.items[0].stackbite_seat.as_deref(), Some("Role"));
        assert_eq!(agy.items[0].safe_label, "abcdefgh");
        assert_eq!(d.page(CoachTab::Seats, 7, 1, true, true), first);
        assert_eq!(fake.specs.lock().unwrap().len(), 3);
        let new = d.page(CoachTab::Seats, 42, 1, true, true);
        assert_eq!(new.items[0].session_id, "new");
        let rest = d.page(CoachTab::Agy, agy.next_offset, 25, false, true);
        assert_eq!((rest.total, rest.next_offset), (3, 3));
        assert_eq!(rest.items[0].session_id, "abcdefgh-3");
        assert_eq!(
            d.page(CoachTab::Agy, 0, 1, false, true).items[0].stackbite_seat,
            None
        );
        let failed = d.page(CoachTab::Seats, 10, 1, true, true);
        assert!(failed.items.is_empty() && !failed.problems.is_empty());
        assert_eq!(d.page(CoachTab::Seats, 0, 1, false, true), new);
        assert_eq!(fake.specs.lock().unwrap().len(), 6);
    }

    #[test]
    fn file_seats_verify_filenames_and_fall_back_for_unmatched_headers() {
        let home = Home::new("mixed-seats");
        home.write(
            ".claude/projects/project/claude-id.jsonl",
            &[json!({"sessionId":"other","cwd":home.0})],
        );
        home.write(
            ".claude/projects/project/unrelated.jsonl",
            &[json!({"sessionId":"claude-id","cwd":home.0})],
        );
        let mut seats = vec![
            json!({"is_alive":true,"detected_provider":"claude","provider_session_id":"claude-id"}),
        ];
        for i in 0..27 {
            let id = format!("pi-{i}");
            let name = if i == 0 {
                "prefix_pi-0".into()
            } else {
                format!("unrelated{i}")
            };
            home.write(
                &format!(".pi/agent/sessions/project/{name}.jsonl"),
                &[json!({"type":"session","id":id,"cwd":home.0})],
            );
            seats.push(json!({"is_alive":true,"detected_provider":"pi","provider_session_id":id}));
        }
        let fake = Fake::new([json!(seats).to_string()]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let first = d.page(CoachTab::Seats, 0, 25, true, true);
        assert_eq!(first.seat_tags.unwrap().len(), 28);
        assert_eq!(first.items.len(), 25);
        let next = d.page(CoachTab::Seats, 25, 25, false, true);
        assert!(next.seat_tags.is_none());
        assert_eq!(next.items.len(), 3);
        let rows: Vec<_> = first.items.iter().chain(&next.items).collect();
        assert!(rows.iter().any(|r| r.session_id == "claude-id"));
        assert_eq!(rows.iter().filter(|r| r.session_path.is_some()).count(), 27);
        assert_eq!(fake.specs.lock().unwrap().len(), 1);
    }

    #[test]
    fn opencode_before_seats_collects_all_live_dirs_and_keeps_the_snapshot() {
        let home = Home::new("open-dirs");
        let mut alternate = fs::canonicalize(&home.0).unwrap();
        if cfg!(windows) {
            alternate = PathBuf::from(alternate.to_string_lossy().to_uppercase());
        }
        let seats = json!([
            {"is_alive":true,"cwd":home.0,"detected_provider":"unknown"},
            {"is_alive":true,"cwd":alternate,"detected_provider":"pi"},
            {"is_alive":false,"cwd":home.0.join("dead")}
        ]);
        let list = json!([{"id":"listed","directory":home.0,"updated":15},{"id":"old","directory":home.0,"updated":5}]);
        let fake = Fake::new([
            seats.to_string(),
            list.to_string(),
            list.to_string(),
            seats.to_string(),
            "bad".into(),
            "bad".into(),
        ]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let page = d.page(CoachTab::OpenCode, 0, 1, false, true);
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].session_id, "listed");
        {
            let specs = fake.specs.lock().unwrap();
            assert_eq!(specs.len(), 3);
            assert_eq!(specs[0].program, Path::new("stackbite-room"));
            assert!(specs[1..].iter().any(|s| s.cwd.as_ref() == Some(&home.0)));
        }
        let failed = d.page(CoachTab::OpenCode, 1, 25, true, true);
        assert_eq!(failed.offset, 0);
        assert!(failed.items.is_empty() && !failed.problems.is_empty());
        let rest = d.page(CoachTab::OpenCode, page.next_offset, 1, false, true);
        assert_eq!(rest.items[0].session_id, "old");
        assert!(!rest.has_more);
        assert_eq!(fake.specs.lock().unwrap().len(), 6);
    }

    #[test]
    fn opencode_doubles_on_raw_count_even_when_rows_are_invalid() {
        let home = Home::new("open-count");
        let mut list = vec![Value::Null; OPENCODE_INITIAL_LIMIT];
        let first = json!(list).to_string();
        list.push(json!({"id":"extra","directory":home.0}));
        let fake = Fake::new([first, json!(list).to_string()]);
        let page = home.discovery(&fake, &CancelToken::new()).page(
            CoachTab::OpenCode,
            0,
            25,
            false,
            false,
        );
        assert_eq!(page.items[0].session_id, "extra");
        let specs = fake.specs.lock().unwrap();
        assert_eq!(specs[0].args.last().unwrap(), "1000");
        assert_eq!(specs[1].args.last().unwrap(), "2000");
    }

    #[test]
    fn agy_failed_refresh_leaves_the_next_page_available() {
        use crate::cli_reply::{ProcessTreeHandle, SpawnedPipes};
        use std::io;
        struct Offline;
        impl CliProcessSpawner for Offline {
            fn resolve(&self, _: &str) -> io::Result<SpawnSpec> {
                Err(io::ErrorKind::NotFound.into())
            }
            fn spawn_piped(
                &self,
                _: &SpawnSpec,
            ) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)> {
                panic!("unavailable program should not run")
            }
        }
        let cancel = CancelToken::new();
        let mut lister = SystemCliSessionLister::new(Arc::new(Fake::new([AGY.into()])));
        let first = lister.list_page(CoachTab::Agy, 0, 1, false, &cancel);
        assert_eq!((first.total, first.next_offset), (3, 1));
        lister.0 = Arc::new(Offline);
        let failed = lister.list_page(CoachTab::Agy, first.next_offset, 1, true, &cancel);
        assert_eq!(failed.offset, 0);
        assert!(failed.items.is_empty() && !failed.problems.is_empty());
        let next = lister.list_page(CoachTab::Agy, first.next_offset, 1, false, &cancel);
        assert_eq!(next.items[0].session_id, "abcdefgh-3");
        let end = lister.list_page(CoachTab::Agy, usize::MAX, 25, false, &cancel);
        assert_eq!((end.total, end.next_offset), (3, 3));
        assert!(end.items.is_empty() && !end.has_more);
    }

    #[test]
    fn file_page_reads_later_headers_on_demand_and_cancel_keeps_index() {
        let home = Home::new("on-demand");
        let newest = home.write(
            ".pi/agent/sessions/project/recent.jsonl",
            &[json!({"type":"session","id":"recent","cwd":home.0})],
        );
        File::options()
            .write(true)
            .open(newest)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        let old = ".pi/agent/sessions/project/old.jsonl";
        home.write(old, &[Value::Null]);
        let fake = Fake::new([]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let first = d.page(CoachTab::Pi, 0, 1, false, true);
        assert_eq!((first.total, first.next_offset), (2, 1));
        home.write(old, &[json!({"type":"session","id":"old","cwd":home.0})]);
        home.write(
            ".pi/agent/sessions/project/extra.jsonl",
            &[json!({"type":"session","id":"extra","cwd":home.0})],
        );
        let stopped = CancelToken::new();
        stopped.cancel();
        let cancelled = home
            .discovery(&fake, &stopped)
            .page(CoachTab::Pi, 1, 25, true, true);
        assert!(cancelled.items.is_empty() && !cancelled.problems.is_empty());
        let next = d.page(CoachTab::Pi, first.next_offset, 25, false, true);
        assert_eq!((next.total, next.next_offset), (2, 2));
        assert_eq!(next.items[0].session_id, "old");
        assert!(fake.specs.lock().unwrap().is_empty());
    }

    #[test]
    fn seats_metadata_failure_still_updates_cwds_and_tags_while_preserving_seat_rows() {
        let home = Home::new("seats-meta-fail");
        let extra = home.0.join("fresh-workspace");
        fs::create_dir(&extra).unwrap();
        home.write(
            ".claude/projects/p/s1.jsonl",
            &[json!({"type":"user","cwd":home.0,"sessionId":"s1","message":{"role":"user","content":"hi"}})],
        );
        let initial_seats = json!({"seats":[
            {"is_alive":true,"detected_provider":"claude","provider_session_id":"s1","role_title":"OldRole","cwd":home.0}
        ]});
        let updated_seats = json!({"seats":[
            {"is_alive":true,"detected_provider":"claude","provider_session_id":"missing-id","role_title":"NewRole","cwd":extra}
        ]});
        let fake = Fake::new([
            initial_seats.to_string(),
            updated_seats.to_string(),
            "[]".into(),
            "[]".into(),
        ]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let first = d.page(CoachTab::Seats, 0, 25, true, true);
        assert_eq!(first.items.len(), 1);
        assert_eq!(first.items[0].safe_label, "OldRole");

        // Second Seats refresh: stackbite-room succeeds, but metadata lookup for `missing-id` fails.
        let second = d.page(CoachTab::Seats, 0, 25, true, true);
        assert!(second.items.is_empty() && !second.problems.is_empty());
        // Fresh seat_tags are propagated despite metadata failure.
        let tags = second.seat_tags.expect("seat_tags present");
        assert_eq!(
            tags,
            vec![(Agent::Claude, "missing-id".into(), "NewRole".into())]
        );
        // Prior seat_rows snapshot is preserved on non-refresh reads.
        let preserved = d.page(CoachTab::Seats, 0, 25, false, true);
        assert_eq!(preserved.items.len(), 1);
        assert_eq!(preserved.items[0].session_id, "s1");

        // Subsequent first OpenCode visit uses the updated `alive_cwds` (`extra`).
        let _ = d.page(CoachTab::OpenCode, 0, 25, false, true);
        let specs = fake.specs.lock().unwrap();
        assert!(specs.iter().any(|s| s
            .cwd
            .as_deref()
            .is_some_and(|c| dir_key(c) == dir_key(&extra))));
    }

    #[test]
    fn walk_dated_skips_unreadable_subdirectory_and_keeps_readable_siblings() {
        let home = Home::new("walk-skip");
        let root = home.0.join(".claude/projects");
        let bad = root.join("blocked");
        fs::create_dir_all(&bad).unwrap();
        home.write(
            ".claude/projects/ok/good.jsonl",
            &[json!({"type":"user","cwd":home.0,"sessionId":"good","message":{"role":"user","content":"ok"}})],
        );
        let cancel = CancelToken::new();
        let mut paths = Vec::new();
        let mut skipped = false;
        walk_dated_with(&root, 1, true, &cancel, &mut paths, &mut skipped, &|p| {
            if p == bad {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "denied",
                ))
            } else {
                fs::read_dir(p)
            }
        })
        .unwrap();
        assert!(skipped);
        assert_eq!(paths.len(), 1);
        assert!(paths[0].0.ends_with("good.jsonl"));
    }

    #[test]
    fn failed_file_refresh_with_unreadable_subdirs_preserves_cached_file_index() {
        let home = Home::new("preserve-file-index");
        let root = home.0.join(".claude/projects");
        let dir = root.join("proj");
        home.write(
            ".claude/projects/proj/a.jsonl",
            &[json!({"type":"user","cwd":home.0,"sessionId":"a","message":{"role":"user","content":"one"}})],
        );
        let second = home.write(
            ".claude/projects/proj/b.jsonl",
            &[json!({"type":"user","cwd":home.0,"sessionId":"b","message":{"role":"user","content":"two"}})],
        );
        File::options()
            .write(true)
            .open(second)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        let fake = Fake::new([]);
        let cancel = CancelToken::new();
        let d = home.discovery(&fake, &cancel);
        let first = d.page(CoachTab::Claude, 0, 1, false, false);
        assert_eq!(
            (first.total, first.next_offset, first.items.len()),
            (2, 1, 1)
        );
        assert!(first.has_more);

        // Refresh fails to read the project subdirectory (yields 0 items + problem):
        // existing cached file_index must stay intact for subsequent pagination.
        let mut failed_refresh = CliSessionPage {
            tab: CoachTab::Claude,
            offset: 0,
            next_offset: 0,
            items: Vec::new(),
            total: 0,
            has_more: false,
            problems: Vec::new(),
            seat_tags: None,
        };
        d.fill_files(Agent::Claude, &mut failed_refresh, 1, true, &|p| {
            if p == dir {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "denied",
                ))
            } else {
                fs::read_dir(p)
            }
        })
        .unwrap();
        assert!(failed_refresh.items.is_empty() && !failed_refresh.problems.is_empty());

        // Next page from existing cursor still reads the second session from preserved cache.
        let next = d.page(CoachTab::Claude, first.next_offset, 1, false, false);
        assert_eq!((next.total, next.next_offset, next.items.len()), (2, 2, 1));
        assert_ne!(next.items[0].session_id, first.items[0].session_id);
        assert!(!next.has_more);
    }
}

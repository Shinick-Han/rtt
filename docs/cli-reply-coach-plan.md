# RTT CLI Agent Reply Coach Plan (`docs/cli-reply-coach-plan.md`)

> Goal: Allow RTT's live reply coach (`Space` / `Enter` / `r`) to route recent captions and session context to a user-selected local CLI agent session (**Claude Code**, **Codex**, **Pi**, or **OpenCode**, with live **StackBite Seats** auto-pinned at the top), continuing directly on that session so suggestions reflect domain/codebase expertise, while letting the user switch freely between the default small API model and any CLI agent session from Live, Settings, or CLI flags.

Size: core about 1,350 non-test Rust lines; stop and report if total production code passes 3,300 lines (`anti-defensive-build` `3 x N` ceiling; §3 safety/ownership/process-tree guards win over line count if ever in tension). Zero new external Cargo dependencies (adds only the `"Win32_System_JobObjects"` and `"Win32_System_Pipes"` features to the existing `windows` dependency in `rtt-runtime/Cargo.toml`).

---

## 1. Confirmed User Decisions

1. **Supported CLI Agents**: Unified support for **Claude Code (`claude`)**, **Codex (`codex`)**, **Pi (`pi`)**, and **OpenCode (`opencode`)**, plus auto-listing live **StackBite Seats** (`stackbite-room seats --output json`) pinned at the top when RTT runs inside a StackBite room.
2. **Session Execution Mode**: **Continue directly on the original session** (no `--fork-session`, no `--ephemeral`, no `--no-session`). Each `Space` trigger appends a turn to the chosen session's real history so the agent builds continuous meeting context across turns and the user can follow up in that exact session after the meeting.
   - **Concurrent open-terminal note**: Each CLI writes turns to the session log on disk. If another interactive terminal already holds that exact session open in memory (e.g., an open Pi/Claude/Codex TUI with its own in-memory leaf/history state), that live terminal does not reload externally appended turns and continuing inside it can branch from its old in-memory leaf. Keep that terminal idle/closed during the meeting, or reopen/resume the session after the meeting to continue from RTT's appended turns.
3. **Switching UX**:
   - **Live tab**: instant bottom overlay picker via **`F6`** (and `c` / Korean `ㅊ` alias) to toggle between `API (<reply_model>)` and any discovered CLI session, plus `t` to toggle supported tool mode (`No tools` ↔ `Read-only`) and `r` to refresh sessions.
   - **Settings popup (`F1`)**: `Reply coach` row directly under `Reply model`, opening the shared picker dropdown (available even when no API key is configured).
   - **CLI flags**: one-shot launch overrides (`--reply-agent`, `--reply-session`, `--reply-cwd`, `--reply-tools`) that apply to the current run without overwriting `config.json`.
4. **C-SEC Transmission Scope**: In API mode, RTT sends captions/context only to the configured API provider. When the user explicitly selects a CLI Agent session as the Reply Coach, RTT sends the recent reply transcript window and prompt context (`topic`, `glossary`, `notes`, `vault` excerpts) to that user-selected local CLI executable and its configured provider.

---

## 2. Stage 0 Empirical Verification Matrix (Observed on This Windows PC)

All 4 CLIs were verified with real disposable 2-turn create → resume → codeword-recall runs (cleaned up immediately after), plus live `stackbite-room seats --output json` inspection:

| CLI & Installed Version | Windows Entry Point (`PATH`) | Verified Hard Tool Enforcement (`NoTools` / `ReadOnly`) | Verified 2-Turn Same-ID Resume & Recall | Verified Authoritative Final Output Event |
|---|---|---|---|---|
| **Claude Code** `2.1.358` | `claude.exe` | **`NoTools`** (default): `--safe-mode --permission-prompts none --strict-mcp-config --tools ""` → observed `init.tools = []` (zero tools, zero MCP, zero hooks/plugins).<br>**`ReadOnly`**: `--safe-mode --restricted --permission-prompts none --strict-mcp-config --tools Read,Grep,Glob` → observed `init.tools = ["Glob", "Grep", "Read"]`. | `rc=0`, `same_sid=true`, Turn 2 recalled `MANGO42` | `{"type":"result","subtype":"success","is_error":false,"result":"..."}` (streaming preview from `stream_event.event.delta.text`) |
| **Codex** `0.180.0` | `codex.exe` (and npm `codex.cmd` → `node.exe`) | **`NoTools` NOT supported**: Codex 0.180.0 keeps built-in `functions.exec` and `collaboration.*` registered even with `--ignore-user-config` and `--disable shell_tool/unified_exec/multi_agent`. Per MF-1, requesting `NoTools` for Codex **fails cleanly** (`CliAgentKind::supports_tool_mode` returns `false`) rather than silently widening.<br>**`ReadOnly`** (default & only mode for Codex): `codex exec -s read-only --ignore-user-config --web-search disabled --json --skip-git-repo-check resume <id> -` (enforces read-only sandbox, drops user MCP servers via `--ignore-user-config`, disables web search, rejects interactive approvals). | `rc=0`, `turn.completed=true`, Turn 2 recalled `MANGO42` (`--no-subagents` must NOT be passed to `resume`) | `turn.completed` + last `item.completed` where `item.type == "agent_message"` (ignore `item.type == "error"` config warnings) |
| **Pi** `1.11.0` | `pi.cmd` → `%dp0%\node_modules\@earendil-works\pi-coding-agent\dist\bundle\cli.js` (spawned directly via `node.exe`, bypassing `cmd.exe`) | **`NoTools`** (default): `--no-tools --no-mcp --no-extensions` → observed `<tools>\n(none)`.<br>**`ReadOnly`**: `--tools read,grep,find,ls --no-mcp --no-extensions`. | `rc=0`, `same_sid=true`, `agent_settled.aborted=false`, Turn 2 recalled `MANGO42` via exact JSONL path | `agent_settled.aborted == false` + final assistant `message_end.message` (`stopReason` not error/aborted), `content[].type == "text"` (streaming preview from `message_update.assistantMessageEvent.delta`) |
| **OpenCode** `2.6.7` | `opencode.exe` (and npm `opencode.cmd` → `opencode.exe`) | Process-local `OPENCODE_CONFIG_CONTENT` defines ephemeral primary agents without touching `~/.config/opencode/opencode.json` (verified via `opencode debug agents --standalone`):<br>**`NoTools`** (default): `--agent rtt-notools` (`permissions: [{"action":"*","resource":"*","effect":"deny"}]`).<br>**`ReadOnly`**: `--agent rtt-readonly` (`*` deny, then `read`/`grep`/`glob`/`list` allow + `*.env`/`*.env.*` deny). | `rc=0`, `same_sid=true`, Turn 2 recalled `MANGO42` (`--standalone` required to avoid background service hang) | Exit `0`, no error event, text parts from final step (`{"type":"text","part":{"type":"text","text":"..."}}`) |
| **StackBite** | `stackbite-room.exe` | Only invoked when `STACKBITE_ROOM_ID` or `STACKBITE_CONTEXT_FILE` env var is set. | Live Codex seat verified to expose exact `"provider_session_id"` (UUID) alongside `"role_title"`, `"detected_provider"`, `"cwd"`, `"is_alive"`. | Exact `provider_session_id` match ONLY (no cwd guessing). |

---

## 3. Data Contracts & Persistence

### 3.1 `crates/rtt-core` (Bump `CONTRACT_VERSION` `12 -> 13` in `src/lib.rs` and update pinned version tests in `src/lib.rs` & `src/notes.rs`)

1. **New types in `crates/rtt-core/src/llm.rs`** (re-exported from `crates/rtt-core/src/lib.rs`):
   - `CliAgentKind`:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
     pub enum CliAgentKind {
         #[serde(rename = "claude")]
         Claude,
         #[serde(rename = "codex")]
         Codex,
         #[serde(rename = "pi")]
         Pi,
         #[serde(rename = "opencode")]
         OpenCode,
     }
     ```
     Methods: `as_str()`, `parse()`, `label()`, `ALL`, `default_tool_mode(self) -> CliToolMode` (`ReadOnly` for `Codex`, `NoTools` for others), `supports_tool_mode(self, mode: CliToolMode) -> bool` (`false` only for `(Codex, NoTools)`).
   - `CliToolMode`:
     ```rust
     #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
     #[serde(rename_all = "kebab-case")]
     pub enum CliToolMode {
         #[default]
         NoTools,   // serde: "no-tools", CLI flag accepts "none" | "no-tools"
         ReadOnly,  // serde: "read-only", CLI flag accepts "read-only"
     }
     ```
     Methods: `as_str()`, `parse()`, `label()`, `toggle()`.
   - `ReplyBackend`:
     ```rust
     #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
     #[serde(tag = "kind", rename_all = "kebab-case")]
     pub enum ReplyBackend {
         #[default]
         Api,
         CliSession {
             agent: CliAgentKind,
             /// Concrete session ID (UUID / OpenCode session ID). Never `"last"` after resolution.
             session_id: String,
             /// Verified absolute JSONL session file path (required for Pi so Pi never prompts to fork
             /// or silently creates a new session).
             #[serde(default, skip_serializing_if = "Option::is_none")]
             session_path: Option<PathBuf>,
             /// Verified working directory of the session.
             #[serde(default, skip_serializing_if = "Option::is_none")]
             cwd: Option<PathBuf>,
             /// Safe short display name persisted in config.json (folder basename or StackBite role title;
             /// NEVER user prompt text).
             #[serde(default)]
             label: String,
             #[serde(default)]
             tool_mode: CliToolMode,
         },
     }
     ```
     Helpers: `is_cli(&self) -> bool`, `short_label(&self, api_model: &str) -> String`.
   - `CliSessionCandidate` (in-memory discovery row; `title` is never persisted to `config.json`):
     ```rust
     #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
     pub struct CliSessionCandidate {
         pub agent: CliAgentKind,
         pub session_id: String,
         #[serde(default, skip_serializing_if = "Option::is_none")]
         pub session_path: Option<PathBuf>,
         #[serde(default, skip_serializing_if = "Option::is_none")]
         pub cwd: Option<PathBuf>,
         /// Safe short name for config persistence (folder basename or StackBite seat title).
         pub safe_label: String,
         /// In-memory display preview (Claude ai-title / Codex thread_name / Pi prompt / OpenCode title).
         pub title: String,
         pub updated_ms: u64,
         /// Populated ONLY when a live StackBite seat has an exact matching `provider_session_id`.
         #[serde(default, skip_serializing_if = "Option::is_none")]
         pub stackbite_seat: Option<String>,
     }
     ```
   - `CliSessionLister: Send + Sync`:
     ```rust
     pub trait CliSessionLister: Send + Sync {
         fn list(&self, cancel: &CancelToken) -> (Vec<CliSessionCandidate>, Vec<String>);
     }
     ```
   - `SharedReplyBackend` (`#[derive(Clone, Default)]` wrapping `Arc<RwLock<ReplyBackend>>`, poison-safe `get()` / `set()` / `is_cli()`).
   - `LlmError::Cli(String)` (`#[error("{0}")]`) for actionable, sanitized CLI spawn/exit/policy errors. Update `crates/rtt-testkit/src/llm.rs:564–578` all-variants error test.
   - `ReplySuggester`: keep `ReplyRequest` unchanged and add one default method so existing fakes and request literals stay untouched:
     ```rust
     fn suggest_with_backend(
         &self,
         req: &ReplyRequest,
         _target: &ReplyBackend,
         on_delta: &mut dyn FnMut(&str),
         cancel: &CancelToken,
     ) -> Result<ReplyOutput, LlmError> {
         self.suggest(req, on_delta, cancel)
     }
     ```
2. **`crates/rtt-core/src/provider.rs:233`** (`LlmAvailability`):
   - Keep `available(&self) -> bool` exclusively for API key availability (Translation, Notes, Say, and API-mode Reply).
   - Add one default method (zero breaking change to `FixedAvailability`, `LlmSwitch`, or tests, and avoids adding new fields to `PipelineDeps` or `AssemblyConfig`!):
     ```rust
     /// Snapshots the currently active reply backend for the next reply request.
     fn active_reply_backend(&self) -> ReplyBackend {
         ReplyBackend::Api
     }
     ```
3. **`crates/rtt-core/src/ui.rs`**:
   - Add `UiCommand::CancelReply` so `Esc` during `ReplyState::Generating` immediately cancels the active `CancelToken` and terminates the CLI process tree.
4. **`crates/rtt-core/src/config.rs`**:
   - Add `#[serde(default)] pub reply_backend: ReplyBackend` to `Config` (defaults to `ReplyBackend::Api`).

### 3.2 `crates/rtt-store/src/config.rs`

- Parse `"reply_backend"` resiliently in `parse_config_str`:
  - Accepts `{"kind":"api"}` or `{"kind":"cli-session", ...}` where `session_id` is non-empty, `session_id != "last"`, `agent.supports_tool_mode(tool_mode)` holds, and for `Pi` `session_path` is present.
  - Invalid values fall back to `ReplyBackend::Api` and emit one clear startup notice.
- Persistence reuses `rtt_store::update_config_keys(data_dir, &[("reply_backend", value)])`.

### 3.3 `crates/rtt-session-core/src/lib.rs` (Bump `SESSION_CONTRACT_VERSION` `10 -> 11`)

- `SettingsCommand`: add `ListCliSessions` and `SetReplyBackend(ReplyBackend)` (update manual `fmt::Debug` exhaustive match at `1043–1082`).
- `SettingsTask`: add `ListingCliSessions` and `SavingReplyBackend`.
- `SettingsStatus`: add `#[serde(default)] pub reply_backend: ReplyBackend` (update unit-test literals at `1625, 1679–1696`).
- `SettingsUpdate`: add `CliSessions { items: Vec<CliSessionCandidate>, problems: Vec<String> }`.

---

## 4. Core Engine: Prompt, Discovery, Process-Tree Runner & Router (`crates/rtt-llm` + `crates/rtt-runtime/src/process_tree.rs`)

### 4.1 Turn-Local Coaching Prompt via Stdin (`crates/rtt-llm/src/prompts.rs`)

- **No `--append-system-prompt` on argv**: ALL prompt text is sent over UTF-8 LF **stdin** for all 4 CLIs. This simultaneously prevents Windows `.cmd` multiline truncation (MF-2), bypasses Claude 2.1.358's `--system-prompt-snapshot` caching on resume (MF-3), and keeps coaching instructions scoped to the current turn so resuming the session normally after the meeting does not permanently stick coaching rules into the session's system prompt.
- `format_cli_reply_stdin(req: &ReplyRequest, tool_mode: CliToolMode) -> String`:
  - Concise `[RTT Live Meeting Reply Coach — for this turn only]` directive explaining that the user is in a live meeting and wants 3 distinct, natural spoken replies grounded in this session's project/codebase context.
  - Instructs strict output template (`▶ <last sentence>` + 3 replies, 4 lines when `conversation == Some(gloss)` or 8 lines when glossed), no labels/numbering/preface, and explicit no-mutation rule (plus "answer immediately from session memory without calling tools" in `NoTools`).
  - Appends optional `format_prompt_context(&req.prompt_context)` and the recent transcript lines.

### 4.2 Process-Tree Execution Seam (`crates/rtt-llm/src/cli_reply.rs` + `crates/rtt-runtime/src/process_tree.rs`)

- `rtt-llm` keeps `#![forbid(unsafe_code)]`.
- Define a small trait in `rtt-llm`:
  ```rust
  pub trait ProcessTreeHandle: Send {
      fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>>;
      fn terminate_tree(&mut self);
  }
  pub trait CliProcessSpawner: Send + Sync {
      fn spawn_piped(&self, spec: &SpawnSpec) -> io::Result<(Box<dyn ProcessTreeHandle>, SpawnedPipes)>;
  }
  ```
- **Windows Production Implementation (`crates/rtt-runtime/src/process_tree.rs`)**:
  - Uses `windows` crate (`Win32_System_JobObjects` + `Win32_System_Pipes` added to `rtt-runtime/Cargo.toml`) to create an anonymous Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and stdin/stdout/stderr pipes via `CreatePipe`.
  - Before `CreateProcessW`, calls **`SetHandleInformation(..., HANDLE_FLAG_INHERIT, 0)` on all three parent-side pipe ends** (`stdin_write`, `stdout_read`, `stderr_read`) so only the child-side ends are inherited (ensuring the child receives immediate stdin EOF when the parent drops `stdin_write` and parent readers receive immediate EOF when the child exits).
  - Calls `CreateProcessW` with **`CREATE_SUSPENDED | CREATE_NO_WINDOW`** (`0x0000_0004 | 0x0800_0000`) and `bInheritHandles = true`, immediately **`CloseHandle`s all three child-side pipe ends** in the parent, immediately calls **`AssignProcessToJobObject` BEFORE the child executes instruction 0**, and then calls **`ResumeThread`** (closing the thread handle). If Job Object creation or assignment fails, immediately calls `TerminateProcess` + closes all handles and returns an error without ever resuming or writing stdin!
  - `terminate_tree()` atomically terminates the entire descendant tree via `TerminateJobObject` + closing the Job handle (zero spawn-race orphan grandchildren, zero PID-reuse race, guaranteed OS cleanup even if RTT crashes).
  - Fallback implementation in `rtt-llm` (for non-Windows / unit tests) uses `std::process::Child` (`kill` + `wait`).
- **Windows Entry-Point Resolution (`resolve_cli_entrypoint`)**:
  - Scans `PATH` preferring `.exe` first (`claude.exe`, `codex.exe`, `opencode.exe`).
  - When only a `.cmd` npm shim exists (e.g., `pi.cmd`), parses the standard npm shim line (`"%_prog%" "%dp0%\..."` or `"%dp0%\...exe"`) to resolve the direct `node.exe` + script path (or direct `.exe`), spawning it **directly without `cmd.exe`**. If a `.cmd` file is not a recognizable direct/node shim, fails cleanly instead of silently risking `cmd.exe` argument truncation.
- **Deadlock-Free Streaming & Prompt Cancellation (MF-4)**:
  1. Check `cancel.is_cancelled()` **before** spawning (never send a prompt to an already-cancelled turn).
  2. Spawn stdout line-reader thread and stderr drain thread **first** (stderr always drains to EOF so the child never deadlocks on a full stderr buffer; retains only the first sanitized non-warning error line, max 200 chars).
  3. Spawn stdin writer thread (writes UTF-8 LF prompt and closes stdin immediately) so a slow child cannot block cancellation during stdin write.
  4. Main worker loops on `stdout_rx.recv_timeout(50ms)` checking `cancel.is_cancelled()` every tick; on cancel, calls `handle.terminate_tree()`, joins I/O threads promptly, and returns `Err(LlmError::Cancelled)` well within `implementation-plan.md:286`'s 2 s SLA.
  5. After stdout EOF, loops on `handle.try_wait()` with 50 ms sleep + `cancel.is_cancelled()` check (never blocking `child.wait()`!) so `Esc`, `Ctrl+L`, and app shutdown never hang.

### 4.3 Verified Per-CLI Command Builders & Strict Result Parsing (`crates/rtt-llm/src/cli_reply.rs`)

Before spawning any CLI session turn:
1. Validate `agent.supports_tool_mode(tool_mode)` — fail plainly if unsupported (e.g., `(Codex, NoTools)` → `"Codex CLI does not support No-tools mode; switch to Read-only."`).
2. Validate `cwd` (if `Some(dir)`): `dir.is_dir()` must be true — fail plainly if missing (never silently fall back to RTT's cwd).
3. Validate target session existence:
   - **Pi**: `session_path` must be `Some(path)`, `path.is_file()` must be true, and its L1 `session` header `id` must match `session_id` (prevents Pi from prompting on stdin to fork or creating a new session).
   - **OpenCode**: verify the exact session ID exists via `opencode session export --standalone <id>` (verified on OpenCode 2.6.7: exits `1` with `Session not found` if missing and `0` with session metadata JSON if present, working for any session regardless of list size/age, preventing OpenCode from silently creating a new session!).

Command lines (all arguments single-line ASCII flags/paths; prompt always via stdin):
- **Claude**:
  - `NoTools`: `claude -p --resume <id> --output-format stream-json --verbose --include-partial-messages --safe-mode --permission-prompts none --strict-mcp-config --tools ""`
  - `ReadOnly`: `claude -p --resume <id> --output-format stream-json --verbose --include-partial-messages --safe-mode --restricted --permission-prompts none --strict-mcp-config --tools Read,Grep,Glob`
- **Codex** (`ReadOnly` only):
  - `codex exec -s read-only --ignore-user-config --web-search disabled --json --skip-git-repo-check resume <id> -`
- **Pi**:
  - `NoTools`: `<node> <pi_cli_js> -p --session <abs_jsonl_path> --mode json --no-tools --no-mcp --no-extensions`
  - `ReadOnly`: `<node> <pi_cli_js> -p --session <abs_jsonl_path> --mode json --tools read,grep,find,ls --no-mcp --no-extensions`
- **OpenCode**:
  - Env `OPENCODE_CONFIG_CONTENT` injects ephemeral primary agents `rtt-notools` and `rtt-readonly` (exact verified permission lists from §2).
  - `opencode run --standalone --agent <rtt-notools | rtt-readonly> -s <id> --format json`

Authoritative Completion & Parsing (MF-6):
- Maintain `streaming_preview: String` (fed to `on_delta`) separately from authoritative final state:
  - **Claude**: `stream_event` `text_delta` → preview; `result` event → if `is_error == true || subtype != "success"` set `saw_error`, else set `completed_ok = true` and `final_answer = result.result`.
  - **Codex**: `item.completed` with `item.type == "agent_message"` → overwrite `final_answer` (always keeps the LAST final agent message, ignoring pre-tool text and ignoring `item.type == "error"` config warnings) and push preview; `turn.completed` → `completed_ok = true`; `turn.failed` / top-level `error` → `saw_error`.
  - **Pi**: `message_update` `text_delta` → preview; track `last_assistant_result: Option<Result<String, String>>` overwritten on every assistant `message_end` (`stopReason == "error" | "aborted"` → `Err(reason)`, normal stop → `Ok(concatenated text blocks)`), so an earlier transient attempt that Pi internally retried (`willRetry: true`) and succeeded on is NOT falsely failed! Judge final outcome ONLY from exit status `0`, `agent_settled.aborted == Some(false)`, and `last_assistant_result == Some(Ok(text))`.
  - **OpenCode**: `type == "text"` → append to current step text & preview; `type == "step_start"` → reset current step text so pre-tool steps don't merge into final reply; `type == "error"` → `saw_error`; `type == "step_finish"` → snapshot `final_answer`; exit `0` without `saw_error` → `completed_ok = true`.
- For **all 4 CLIs**: if exit status is non-zero, `saw_error.is_some()`, or `!completed_ok`, return `Err(LlmError::Cli(sanitized_reason))` — **never** promote partial output to `ReplyState::Done`. Furthermore, if `final_answer` is `None` or `final_answer.trim().is_empty()`, return `Err(LlmError::BadResponse("CLI agent returned empty reply".into()))`.
- **Strict CLI Coaching Format Gate before `parse_reply`**:
  - Split `final_answer` into non-empty trimmed lines: call `crate::parse_reply(&final_answer, glossed)` ONLY when line 1 starts with `▶` AND the non-empty line count is strictly `4` (when `!glossed`) or `8` (when `glossed`). Otherwise return `ReplyOutput { raw: final_answer, parsed: None, usage: Usage::default() }` so richer prose renders cleanly as raw text instead of mangled reply options.

### 4.4 Session Discovery (`crates/rtt-llm/src/cli_sessions.rs`)

`SystemCliSessionLister` implements `CliSessionLister` (uses the same cancellable `CliProcessSpawner` for `opencode` / `stackbite-room` subprocesses and checks `cancel.is_cancelled()` between directory entries):
- **No arbitrary 30/40 file caps** (cut per Astra audit):
  1. **Claude Code**: Walks `<HOME>/.claude/projects/*/*.jsonl` (sorted newest-first by mtime). Reads only lightweight metadata (first few KB for `sessionId`/`cwd`/first user prompt + last 64 KB tail for `custom-title`/`ai-title`/`summary`) so even 1,500+ files scan cleanly without reading megabytes of tool logs.
  2. **Codex**: Reads `<HOME>/.codex/session_index.jsonl` into an `id -> (thread_name, updated_at)` map, then walks all `<HOME>/.codex/sessions/*/*/*/*.jsonl` reading **only line 1** (`session_meta.payload.{id,cwd}`) so every session (including older RTT sessions beyond top 40) gets exact `cwd` and title in milliseconds.
  3. **Pi**: Walks all `<HOME>/.pi/agent/sessions/*/*.jsonl`, reading line 1 (`session.{id,cwd}`) and scanning only until the first `message` with `role == "user"` text (handles both string and `[{"type":"text","text":...}]`). Stores `session_path = Some(abs_path)`.
  4. **OpenCode**: When `opencode` resolves on `PATH`, runs `opencode session list --standalone --format json -n 100000` (passing an explicit large `-n` to bypass OpenCode's default 100-item cutoff; cancellable via `cancel` / `terminate_tree()`) in the current working directory + any unique live StackBite seat `cwd`s, deduplicating by `id`.
  5. **StackBite Live Seats**: Only when `STACKBITE_ROOM_ID` or `STACKBITE_CONTEXT_FILE` is set and `stackbite-room` resolves on `PATH`, runs `stackbite-room seats --output json` (cancellable). For each alive seat whose `detected_provider` maps to `Claude`/`Codex`/`Pi`/`OpenCode`:
     - Reads exact `provider_session_id` (ignoring empty or `"room:*"`).
     - If matched in the discovered list, sets `stackbite_seat = Some(role_title)` and `safe_label = role_title`.
     - If `provider_session_id` is non-empty and not yet in the list, resolves it through the unified `resolve_cli_session` helper below (populating Pi's verified `session_path`, OpenCode's verified existence/directory via `opencode session export --standalone <id>`, or Claude/Codex metadata) before synthesizing a pinned candidate; skips/reports a problem if the underlying session cannot be verified.
     - Seats **without** an explicit `provider_session_id` are NOT auto-matched to a random cwd session (MF-5).
- **Ordering**: All `[SB]`-bound live seats pinned unconditionally at top (newest-first), followed by all remaining discovered sessions sorted by `updated_ms` descending (no arbitrary 40-row cap — the picker scrolls cleanly across all items).
- **Unified Concrete Session Resolution (`resolve_cli_session`)**: Used for BOTH `--reply-session <id>` (explicit ID) AND `--reply-session last` (or omitted with `--reply-agent <cli>`), as well as synthesized `[SB]` seats:
  - **Claude**: finds `<id>` across `~/.claude/projects/*/*.jsonl` (or newest in `cwd_hint` for `Last`), extracts verified `cwd`.
  - **Codex**: finds `<id>` across `~/.codex/sessions/*/*/*/*.jsonl` (or newest in `cwd_hint` for `Last`), extracts verified `cwd`.
  - **Pi**: resolves `<id>` (or newest in `cwd_hint` for `Last`) across `~/.pi/agent/sessions/*/*.jsonl` to the verified **absolute `session_path`** and L1 header `cwd` (fails cleanly if not found).
  - **OpenCode**: for explicit `<id>`, verifies existence and extracts `directory` via `opencode session export --standalone <id>` (no 100-item limit); for `Last`, picks newest from `opencode session list --standalone --format json -n 100000` in `cwd_hint`.
  - Re-exported through `rtt_runtime::app::resolve_cli_reply_target(...)` so `rtt-tui` never depends directly on `rtt-llm`.

---

## 5. Pipeline, Settings Controller & Runtime Wiring

1. **`crates/rtt-pipeline/src/engine.rs` & `runtime.rs`** (MF-7 — ZERO changes to `PipelineDeps` or existing test literals!):
   - `PipelineEngine` reads `self.llm_available.active_reply_backend()` (backed by `ReplyRouter`'s `SharedReplyBackend` in production, defaulting to `ReplyBackend::Api` in tests!).
   - In `on_request_reply`:
     - Snapshot `let target = self.llm_available.active_reply_backend();` ONCE at request acceptance!
     - If `!target.is_cli()` → run the exact existing `self.sync_llm_availability()` check (preserving `latched_missing_key` and `MISSING_KEY_REPLY_MESSAGE`!).
     - If `target.is_cli()` → bypass `sync_llm_availability()` so `Space` works with zero API key!
     - Record `is_cli: target.is_cli()` in `InFlightReply` and pass `target` on `PipelineAction::StartReply { job_id, request, target, cancel }`.
   - In `runtime.rs`: `StartReply` calls `reply_suggester.suggest_with_backend(&request, &target, &mut on_delta, &cancel)` — the exact snapshotted target is executed even if the user switches coaches mid-flight.
   - In `on_reply_result`:
     - If `reply.is_cli` → call `self.cost_meter.check_rollover(now)` (flushing if rolled over) and **skip `cost_meter.record_usage(...)`** so `unpriced_model_seen` is NEVER set and existing API cost display stays intact!
     - If `!reply.is_cli` → keep exact existing `cost_meter.record_usage(...)` + `evaluate_budget_guard`.
   - Startup missing-key notice (`engine.rs:1102, 1382`): when `!sync_llm_availability()` and `self.llm_available.active_reply_backend().is_cli()`, adjust notice copy so it does not falsely claim reply suggestions are disabled.
   - Handle `UiCommand::CancelReply`: if `self.in_flight_reply.take()` is `Some(reply)`, call `reply.cancel.cancel()` and emit `UiUpdate::Reply(ReplyState::Idle)` (reusing the exact `Ctrl+L` cancellation path at `engine.rs:2570–2575`).
2. **`crates/rtt-session/src/settings.rs`** (MF-8, MF-10):
   - `SettingsController` holds `reply_backend: SharedReplyBackend`, `cli_session_lister: Arc<dyn CliSessionLister>`, and a per-discovery `CancelToken` (cancelled whenever a new `ListCliSessions` starts, Settings closes, or controller drops!).
   - Reuses existing `generation` counter so stale `CliSessions` results after cancel/refresh are discarded.
   - `status()` reads `reply_backend: self.reply_backend.get()` (always reflecting one-shot CLI overrides as well as applied choices!).
   - `SetReplyBackend(backend)`: validates `backend` (including `supports_tool_mode`), writes `"reply_backend"` via `rtt_store::update_config_keys` FIRST (leaving in-memory `SharedReplyBackend` unchanged if disk write fails!), then updates `self.reply_backend.set(backend)` + `self.config.reply_backend` and emits `SettingsUpdate::Status(self.status())`.
3. **`crates/rtt-runtime/src/assembly.rs` & `app.rs` & `process_tree.rs`** (ZERO changes to `AssemblyConfig` struct literals!):
   - `PreparedAssembly` exposes `pub reply_backend: SharedReplyBackend` (created in Wave 1).
   - `prepare_assembly_with_soniox` constructs `reply_router = Arc::new(ReplyRouter::new(Arc::clone(&llm_switch), reply_backend.clone(), spawner.clone()))` and wires `Arc::clone(&reply_router)` into BOTH `assembly.reply_suggester` AND `assembly.llm_available`!
     - `ReplyRouter::available()` delegates 100% to `llm_switch.available()` (API key availability unchanged).
     - `ReplyRouter::active_reply_backend()` reads `reply_backend.get()`.
     - Because `assembly.llm_available` and `assembly.reply_suggester` ALREADY flow verbatim from `AssemblyConfig` into `PipelineDeps` inside `AssembledRuntime::start_gated_inner` (`assembly.rs:536–549`), **zero new fields are needed on `AssemblyConfig` or `PipelineDeps`**!
   - `new_settings_controller` wires `prepared.reply_backend.clone()` and `Arc::new(SystemCliSessionLister::new(spawner))`.
   - `rtt_runtime::app::resolve_cli_reply_target(...)` exposes concrete CLI session resolution to `rtt-tui` (`runner.rs`), applied to `prepared.reply_backend` BEFORE `new_settings_controller` is called (never writes `config.json`!).

---

## 6. TUI Experience (`crates/rtt-tui`)

1. **Shared `CoachPickerState`** (Astra Suggestion #1 — single state shared by Live `F6` panel and Settings `ReplyCoach` dropdown):
   - Lives in `crates/rtt-tui/src/screens/live/coach_panel.rs` (re-exported for Settings):
     - Row 0: `API · <reply_model>`
     - Rows 1..N: discovered `CliSessionCandidate`s (`[SB] ` prefix in accent style when `stackbite_seat.is_some()`, agent tag, `safe_label`, truncated in-memory `title`, relative age).
     - Tracks `selected`, `scroll_top`, `loading`, `preferred_tool_mode` (user's explicit choice, initialized to current backend's `tool_mode` if non-Codex CLI, else `CliToolMode::NoTools`), and `problems: Vec<String>`.
     - Computes `effective_tool_mode(row)` as a pure projection: returns `CliToolMode::ReadOnly` for `Codex` rows and `self.preferred_tool_mode` for `Claude | Pi | OpenCode` rows. Moving the cursor across a `Codex` row **never** mutates `preferred_tool_mode` (preventing silent permission widening when passing a Codex row!). Pressing `t` toggles `preferred_tool_mode` on Claude/Pi/OpenCode rows and is a no-op on Codex rows (footer shows `Tools: Read-only (Codex)`).
     - `apply_selection()` builds `ReplyBackend::Api` or `ReplyBackend::CliSession` using `safe_label` (NEVER `title`) and `effective_tool_mode(row)`.
2. **Live Tab Integration (`screens/live/{keys.rs,render.rs,reply.rs,coach_panel.rs}`, `keymap.rs`, `key_config.rs`, `hit.rs`, `state/mod.rs`)** (MF-10):
   - New `KeyContext::LiveCoachPanel` (added to `KeyContext` + `state/tests.rs` exhaustive matches).
   - Trigger: **`F6`** (hint `F6 Coach`) and **`c` / `ㅊ`** (Korean 2-beolsik alias, `ModMatch::NoCtrlAlt` so `Ctrl+C` copy/quit is untouched) bound in `LIVE_IDLE_BINDINGS` (covers both `LiveIdle` and `LiveRecordOnly`) and `LIVE_REPLY_OPEN_BINDINGS`, and registered in `key_config.rs` fixed-key conflict checks.
   - `Esc` priority in `state/mod.rs:1775–1804`:
     1. When `KeyContext::LiveCoachPanel` is active → close coach panel (do NOT clear selection behind it).
     2. When `KeyContext::LiveReplyGenerating` is active → if selection/note-delete active, clear that first (preserving existing behavior); otherwise dispatch `Action::CancelReply` → `UiCommand::CancelReply` (bound in `LIVE_REPLY_GENERATING_BINDINGS` with hint `Esc Cancel`).
   - Dedicated `HitTarget::CoachPickerRow(usize)` so clicking a Live coach picker row never collides with Settings `HitTarget::PickerRow`.
   - `SettingsUpdate::Failed { task: SettingsTask::SavingReplyBackend, reason }` surfaces in Live's `notice_text` / alert when Settings popup is closed (MF-8).
   - Reply Dock divider (`reply.rs`): in CLI mode renders `─ Claude · RTT (No tools) ────────` (or `─ Codex · RTT (Read-only) · Thinking… ──` while generating); in API mode renders the unchanged `────`.
3. **Settings Tab (`screens/settings/{mod.rs,keys.rs,render.rs,mouse.rs}`)** (MF-9, MF-10):
   - Add `SettingsRow::ReplyCoach` right below `SettingsRow::ReplyModel` (`SettingsRow::ALL` `16 -> 17`, `OVERVIEW_CONTENT_LINES` `22 -> 23`).
   - Activating `SettingsRow::ReplyCoach` works **even when `settings_status.key.is_none()`** (separate branch from `ReplyModel` in `screens/settings/keys.rs:1181`!).
   - Renders inside Settings via existing `DropdownView` / `render_dropdown` (`SettingsSubView::CoachPicker(CoachPickerState)`), reusing Settings mouse/scrollbar handling cleanly.
4. **CLI Flags (`crates/rtt-tui/src/cli.rs`, `main.rs`, `runner.rs`)** (MF-8):
   - `--reply-agent <api|claude|codex|pi|opencode>`
   - `--reply-session <id|last>` (requires `--reply-agent <cli>`; defaults to `"last"` when `--reply-agent <cli>` is supplied alone; BOTH explicit `<id>` and `"last"` are resolved ONCE at startup via `rtt_runtime::app::resolve_cli_reply_target(...)` into a concrete verified `ReplyBackend::CliSession`!)
   - `--reply-cwd <dir>` (requires `--reply-agent <cli>`)
   - `--reply-tools <none|no-tools|read-only>` (requires `--reply-agent <cli>`; validated against `agent.supports_tool_mode(...)` at CLI parse time so `--reply-agent codex --reply-tools none` exits immediately with a clear error!).
   - Wired through `main.rs` → `TuiLaunchConfig` → `runner.rs` (applied to `prepared.reply_backend` before `new_settings_controller`).

---

## 7. Added Guards (`anti-defensive-build`)

| Guard | Ordinary user action that reaches it | User sees |
|---|---|---|
| Per-CLI hard tool policies (`Claude --safe-mode --tools ...`, `Pi --no-tools/--tools ... --no-mcp --no-extensions`, `OpenCode OPENCODE_CONFIG_CONTENT`, `Codex -s read-only --ignore-user-config`) + reject unsupported `(Codex, NoTools)` | Pressing `Space` in a live meeting on a coding-agent session, or passing `--reply-agent codex --reply-tools none` | Agent drafts replies without editing files, running destructive commands, or hanging on approvals; unsupported mode fails plainly instead of silently widening permissions |
| Exact session/cwd verification (no cwd auto-bind for `[SB]`, Pi verified JSONL path + header ID, OpenCode existence check, `"last"` resolved once, missing `cwd` fails plainly) | Selecting a session from `F6`, running in a repo with multiple StackBite workers, or using a moved folder | Prompts go only to the exact chosen original session; never silently fork, create a new session, or write into another agent's session |
| Single-flight reply + request-time `ReplyBackend` snapshot | Pressing `Space` twice, or switching coaches while a reply is already generating | No duplicate prompt sent; in-flight job finishes on the exact session it started with |
| Win32 Job Object (`CREATE_SUSPENDED` → `AssignProcessToJobObject` → `ResumeThread`) process-tree kill + concurrent pipe draining + non-blocking `try_wait` cancel checks (`Esc`, `Ctrl+L`, shutdown, discovery cancel) | Pressing `Esc` or quitting while a CLI turn (`node.exe` / agent child) is still running | Entire process tree (including immediate grandchildren) terminates cleanly within 2 s; no orphan `node.exe` / background API spend; app shutdown never hangs |
| Authoritative completion event check + strict `▶` 4/8-line gate before `parse_reply` | CLI errors after partial output, emits pre-tool prose, or replies with rich technical paragraphs | Errors show as failures (never partial `Done`); final answer replaces tool chatter; non-template prose renders cleanly as raw text |
| Skip `cost_meter.record_usage` on CLI turns | Using CLI Reply Coach after earlier API translation turns | Existing API cost display stays accurate instead of flipping to `Cost unknown` |
| Safe `label` persisted in `config.json` + sanitized CLI errors | Selecting a session whose first user prompt contains private text, or hitting a CLI error | User prompts never copy into `config.json`; raw stderr/transcripts/secrets never leak to logs or UI |
| Existing `SettingsController` generation check + `config.json` resilient fallback | Refreshing or closing picker during slow discovery, or hand-editing `config.json` | Stale results ignored; bad `config.json` falls back to `Api` with a notice |

---

## 8. Left Out, and the Result

- **No automatic retry on CLI failure**: Retrying risks duplicating turns in the continued session; user sees the error and presses `Space`/`Enter` again if desired.
- **No arbitrary discovery file/display caps (30/40/20)** and **no hardcoded CLI turn timeout**: Older sessions (like older RTT Codex sessions) remain discoverable via lightweight metadata scanning, and long `Read-only` turns run until completion or user `Esc`.
- **No SQLite reader (`rusqlite`) for OpenCode**: Avoids adding a native C build dependency to RTT's 6-platform release; OpenCode discovery queries the current working directory plus live StackBite seat directories via `opencode session list --standalone --format json`.
- **No reading undocumented StackBite state files outside a room**: Outside StackBite, `[SB]` badges are omitted while all local Claude/Codex/Pi/OpenCode sessions still appear normally.
- **No manual session-ID text box in the TUI picker**: Users pick from discovered sessions in `F6`/`F1` or pass an exact ID via `--reply-session <id>`.
- **Translation / Notes / Say unchanged**: Stay on the low-latency API model / Soniox native translate.

---

## 9. Execution Waves & Zero-Overlap File Ownership

To ensure **every parallel Wave 2 worktree builds and runs `cargo test` independently** (respecting `rtt-tui -> rtt-runtime -> {rtt-pipeline, rtt-session}`), Wave 1 leaves the entire workspace compiling green before Wave 2 branches fork:

- **Wave 1 (`rtt/cli-coach-w1` — Contracts, Store, CLI Engine, Complete Workspace Compile Bridge)**:
  - `crates/rtt-core/src/{llm.rs,config.rs,provider.rs,ui.rs,lib.rs,notes.rs}` (`CONTRACT_VERSION` `12 -> 13`)
  - `crates/rtt-session-core/src/lib.rs` (`SESSION_CONTRACT_VERSION` `10 -> 11` + manual `Debug` + tests)
  - `crates/rtt-store/src/config.rs`
  - `crates/rtt-testkit/src/llm.rs`
  - `crates/rtt-llm/src/{lib.rs,prompts.rs,cli_reply.rs,cli_sessions.rs}`
  - Public runtime surface needed by W3 so W3 builds independently of W2:
    - `crates/rtt-runtime/src/assembly.rs` (expose `PreparedAssembly.reply_backend: SharedReplyBackend` initialized from `loaded.config.reply_backend`)
    - `crates/rtt-runtime/src/app.rs` (expose `pub fn resolve_cli_reply_target(...)` delegating to `rtt_llm::cli_sessions::resolve_cli_session`)
  - Complete minimal compile-bridge field/arm updates (no Wave 2 feature logic yet; `PipelineDeps` and `AssemblyConfig` stay unchanged so 0 test literals in `rtt-pipeline/tests/*` or `rtt-tui/tests/integration_tests.rs` break!) in:
    - `crates/rtt-pipeline/src/engine.rs` (`UiCommand::CancelReply` arm)
    - `crates/rtt-session/src/settings.rs` (`SettingsStatus.reply_backend` + `ListCliSessions`/`SetReplyBackend` arms)
    - `crates/rtt-tui/src/{runner.rs,fake_backend.rs}` (`SettingsStatus.reply_backend` literals)
    - `crates/rtt-tui/src/state/mod.rs` (`SettingsStatus.reply_backend` at line 451)
    - `crates/rtt-tui/src/screens/settings/mod.rs` (`SettingsUpdate::CliSessions` arm at lines 412–466)
    - `crates/rtt-tui/examples/tui-demo.rs` (both `UiCommand::CancelReply` arms)
    - `crates/rtt-tui/{src/screens/settings/tests.rs,tests/onboard_ui_tests.rs}` (`SettingsStatus.reply_backend` literals)
    - Verified by `cargo test --workspace` passing 100% green at Wave 1 exit!
  - Wave 1 unit tests: synthetic/anonymized Stage 0 JSONL streaming, Pi internal-retry (`willRetry`) recovery, empty-answer rejection, strict `▶` 4/8-line format gate, error-detection tests for all 4 CLIs, Windows direct-entrypoint & multiline stdin EOF test, unified `resolve_cli_session` (`id` + `last` + Pi `session_path` + OpenCode `export` check) & StackBite exact `provider_session_id` matching tests, `CliAgentKind::supports_tool_mode` tests, `ReplyRouter` tests, `config.json` round-trip/fallback tests.
- **Wave 2 (Parallel after Wave 1 merges into integration branch — strictly zero overlapping files, independent green `cargo test` in each worktree)**:
  - **W2 (`rtt/cli-coach-w2` — Win32 Job Object Process Tree, Pipeline, Session Controller, Runtime Wiring)**:
    - `crates/rtt-runtime/Cargo.toml` (`Win32_System_JobObjects`, `Win32_System_Pipes`)
    - `crates/rtt-runtime/src/{lib.rs,process_tree.rs,assembly.rs,app.rs}` (wires `Win32ProcessSpawner`, `ReplyRouter` into `assembly.reply_suggester` & `assembly.llm_available`, and `SystemCliSessionLister` into `new_settings_controller`)
    - `crates/rtt-pipeline/src/{engine.rs,runtime.rs}` (+ unit/integration tests for request-time target snapshot, API latch preservation, CLI no-key path, `CostMeter` preservation, `CancelReply`)
    - `crates/rtt-session/src/settings.rs` (+ tests for `ListCliSessions`, generation check, cancel-on-drop/refresh, atomic `SetReplyBackend` rollback)
  - **W3 (`rtt/cli-coach-w3` — TUI Live Picker, Settings Row, CLI Flags, UI Tests)**:
    - `crates/rtt-tui/src/{cli.rs,main.rs,runner.rs,keymap.rs,key_config.rs,hit.rs,fake_backend.rs,lib.rs}`
    - `crates/rtt-tui/src/state/{mod.rs,tests.rs}`
    - `crates/rtt-tui/src/screens/live/{mod.rs,keys.rs,render.rs,reply.rs,coach_panel.rs,tests.rs}`
    - `crates/rtt-tui/src/screens/settings/{mod.rs,keys.rs,render.rs,mouse.rs,tests.rs}`
    - `crates/rtt-tui/examples/tui-demo.rs`
    - `crates/rtt-tui/tests/{langfix_ui_tests.rs,setpop_ui_tests.rs,liveui_m1_w3_tests.rs,onboard_ui_tests.rs}`

---

## 10. Final Verification Checklist

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. Scenario tests (automated + live smoke on disposable session):
   - No API key → CLI reply succeeds → switch back to API → existing missing-key guidance works
   - Existing API cost in status bar → CLI reply succeeds → API cost preserved (not `Cost unknown`)
   - Multiple sessions in same cwd + older Codex session + exact StackBite `provider_session_id` pinning
   - `Esc`, `Ctrl+L`, and shutdown during active CLI turn → process tree killed (zero orphan `node.exe` / CLI child processes)
   - Partial output followed by error, pre-tool commentary followed by final answer, and non-template prose fallback
   - `config.json` write failure preserves previous backend and surfaces error in Live when Settings is closed
   - `F6`, `c`, `ㅊ`, key rebinding conflict check, mouse row clicks, and narrow/tiny terminal layouts

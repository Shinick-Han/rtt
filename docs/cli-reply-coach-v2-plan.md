# CLI Reply Coach v2 — RCA & Modification Plan (`agy` + CLI Tabs + StackBite Seats + Lazy Loading)

- **Date:** 2026-12-26 (Rev 4 — resolves GPT 6.3 Astra `xhigh` Round 2 remaining `MF-2, 4, 5, 8` and Suggestions 1–4)
- **Baseline:** `main` @ `82c4f09` (`v0.19.0`, `@bitefoundry/rtt@0.19.0`)
- **Prior spec:** [cli-reply-coach-plan.md](file:///C:/Users/user/source/RTT/docs/cli-reply-coach-plan.md)
- **Status:** APPROVED by independent plan review (GPT 6.3 Astra `xhigh`, Round 3) — ready for implementation

```text
Goal: Add Antigravity (`agy`) CLI as a 5th Reply Coach backend, split the coach picker into dedicated `Seats` + per-CLI tabs (`Seats | Claude | Codex | Pi | OpenCode | Agy`), and replace upfront full-disk scanning with per-tab lazy loading (25 rows/page, all sessions reachable on scroll) plus inline `/` filtering.
Size: core about 510 lines total (Base ~95 lines, W1 ~225 lines / stop line 675, W2 ~190 lines / stop line 570)
Don't: new external crates in Cargo.lock; SQLite readers for internal `agy` DBs; background polling daemons; breaking changes to existing `t`/`r`/`↑`/`↓`/`PgUp`/`PgDn`/`Home`/`End`/`Esc`/`Enter` keys; hard caps that prevent browsing older sessions
Done when: `agy` works end-to-end (discovery, StackBite seat pinning, `--reply-agent agy`, streaming `Space` turns with hard write/command/MCP/URL denial); `Seats` tab isolates live StackBite seats; each CLI tab lazy-loads on visit (25/page, auto-loads next page near bottom via keyboard, mouse wheel, and scrollbar drag up to 100% of sessions, cached cleanly across tab switches/reopens); inline `/` filter, 52×16 narrow layout, and O(early-exit) dropdown width work; all workspace tests and clippy pass
Objections: one section in the report, with file:line evidence
```

---

## Part 1 — Root Cause Analysis (RCA)

All baseline figures below were captured against the owner's real Windows environment on `v0.19.0` (`main@82c4f09`; observed snapshot counts at measurement time were 1,582 Claude / 577 Codex / 116 Pi / 1,601 `agy` sessions).

### 1.1 Why Initial Loading Is Slow & the List Is Hard to Navigate

| # | Root Cause | Exact Code Location | Measured Evidence on This PC |
|---|---|---|---|
| **RC-1** | **Unbounded full-disk content scan on every open.** `Discovery::scan()` walks every historical `.jsonl` file across all CLIs and opens, seeks, reads, and JSON-parses **every single file** before returning anything. | [cli_sessions.rs:297-357](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_sessions.rs#L297-L357) | • **Claude** (`~/.claude/projects/*/*.jsonl`): 1,582 files / 15.0 GB on disk → 115.3 MB read → **632.2 ms warm** (multi-second to 10+ s cold / Defender).<br>• **Codex** (`~/.codex/sessions/*/*/*/*.jsonl`): 577 files / 1.40 GB + 3,686 index lines → **236.9 ms warm**.<br>• **Pi**: 116 files / 128.5 MB → **18.1 ms**.<br>• **Controlled contrast (`stat`-only + 25 file reads)**: Claude drops **632.2 ms → 56.9 ms** (55.1 ms `stat` + 1.8 ms page read, ~1.8 ms per subsequent page); Codex drops **236.9 ms → 34.6 ms** (32.0 ms `stat` + 2.6 ms page read). |
| **RC-2** | **Eager sequential subprocess calls for unused CLIs (especially `opencode`).** `Discovery::list()` always invokes `stackbite-room`, Claude, Codex, Pi, and `opencode --standalone` sequentially on one thread — even when the user only wants a live StackBite seat or one CLI. `dirs: HashSet<Option<PathBuf>>` does not case-normalize Windows paths. | [cli_sessions.rs:277-295](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_sessions.rs#L277-L295)<br>[cli_sessions.rs:415,477-501](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_sessions.rs#L415) | • `stackbite-room seats --output json`: **45.2 ms**.<br>• `opencode session list --standalone --format json`: **1,586 ms cold / 738 ms warm** for **`[]` (0 sessions)** regardless of `-n 25` vs `-n 100000` (pure runtime startup; `--max-count` requires `>= 1`, rejects `0` with exit 1).<br>• Isolating each CLI in a lazy-loaded tab cuts unvisited CLI cost to **0 ms**. |
| **RC-3** | **Zero caching across reopens or tab switches.** Every `F6` / `c` / Settings open constructs a fresh `CoachPickerState` with only `[API]` and waits for every provider again. | [coach_panel.rs:34,151-160](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/live/coach_panel.rs#L151-L160) | Every reopen wipes the list and pays full discovery latency again. |
| **RC-4** | **Flat multi-thousand-row dump, no tabs/filter, and O(2N) per-frame dropdown width scan.** Live StackBite seats and 5 CLIs are mixed into one unsearchable list; Settings `measure_dropdown_width()` scans `view.items` twice on every frame/spinner tick. | [coach_panel.rs:168-215](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/live/coach_panel.rs#L168-L215)<br>[dropdown.rs:324-354](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/dropdown.rs#L324-L354) | • 2,275+ rows today (3,876+ with `agy`) in an 8-row viewport with no agent separation or search.<br>• Settings CoachPicker computes `2 × N` Unicode `display_width()` calls per frame. |

### 1.2 Why Antigravity (`agy`) Is Not Supported & Verified `agy 1.6.4` Contract

- **RC-5 (Missing 5th agent variant + manual StackBite `agy` seat gap):**
  - `CliAgentKind` ([llm.rs:277-327](file:///C:/Users/user/source/RTT/crates/rtt-core/src/llm.rs#L277-L327)) only defines `Claude`, `Codex`, `Pi`, `OpenCode`. `stackbite-room seats --output json` already reports `"detected_provider": "agy"`, which `Agent::parse` drops at [cli_sessions.rs:435](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_sessions.rs#L435).
  - When an `agy` seat runs inside a manual StackBite shell (`agent_kind: "shell"`, `detected_provider: "agy"`), `provider_session_id` can be `null` while `seat_key == env("STACKBITE_SEAT_KEY")` and `env("ANTIGRAVITY_CONVERSATION_ID")` holds that exact terminal's `agy` conversation UUID.

- **Stage 0 Empirical Verification against installed `agy 1.6.4` (`C:\Users\user\AppData\Local\agy\bin\agy.exe`):**

| Capability | Verified Command / Behavior | Empirical Evidence |
|---|---|---|
| **Session discovery** | `agy conversations list --sort age --limit 0` | **429–574 ms** (1,601 rows at measurement). All rows match `ID  SIZE  YYYY-MM-DD HH:MM  STATUS  TITLE`. **Sorted oldest-first** (`--limit 25 --sort age` returns the 25 oldest entries — `--limit 0` + reverse parsing is mandatory). `MODIFIED` is **local wall-clock time**, not UTC. No `cwd` column. |
| **Cross-cwd resume** | `agy --conversation <uuid>` from a different `cwd` (`%TEMP%`) | **Verified working** (`rc=0`, `turns=3`, recalled codeword `PLUM77` on the exact same `conversation_id`). Sessions with `cwd: None` resume cleanly. |
| **Multiline prompt via stdin** | `--input-format stream-json --output-format stream-json --disable-slash-commands` writing one NDJSON line `{"event":"user","message":{"content":"..."}}` to stdin and closing stdin | **Verified working** (`rc=0`, `status=SUCCESS`). Do **not** use `--print=-` (passed literal `"-"` as prompt) or `--mode plan` (ignored when `--disable-slash-commands` is set). |
| **Streaming NDJSON schema** | `step_update` (`step_type == "agent_response"`, `text_delta`) → live preview;<br>`result` (`status == "SUCCESS"`, `response`) → authoritative answer | **Verified working** on live turns; `status != "SUCCESS"` or empty `response` fails cleanly. |
| **Tool safety: `ReadOnly` (NO `read_file(*)` allow!)** | `--settings '{"toolPermission":"request-review","permissions":{"deny":["write_file(*)","command(*)","mcp(*)","read_url(*)","execute_url(*)"]}}'` | **Verified (`rc=0`, no hang):**<br>• `write_file(pwn.txt)` → **hard-denied** (`Matches user-configured deny rule`, `pwn.txt` not created).<br>• `run_command("echo BAD")` → **hard-denied** (`Matches user-configured deny rule`).<br>• `call_mcp_tool(aside/browser_profiles)` → **hard-denied** (`Permission denied for mcp(aside/browser_profiles). Matches user-configured deny rule`).<br>• `read_url_content` → unavailable / blocked by `read_url(*)` deny.<br>• `read_file`: RTT adds **no** `read_file(*)` allow rule; file reads follow the user's own `agy` settings (allowing workspace and `~/.sbrain` reads). |
| **Tool safety: `NoTools` & `search_web` platform limit** | Denying all 6 documented permission namespaces (`read_file(*)`, `write_file(*)`, `command(*)`, `mcp(*)`, `read_url(*)`, `execute_url(*)`) | **Cannot hard-block `search_web` in `agy 1.6.4`:** `read_file`, `write_file`, `run_command`, and `mcp` were blocked, **but `search_web` still executed (`TOOL DONE search_web`)** and `agy 1.6.4` has no `--no-tools` / `--web-search disabled` switch. |

**Security contract & owner-approved exception (`MF-3` resolved):**
1. `CliAgentKind::Agy` supports **`ReadOnly` only** (`default_tool_mode(Agy) = ReadOnly`, `supports_tool_mode(Agy, NoTools) = false`), matching `Codex`.
2. RTT does **not** inject `allow: ["read_file(*)"]`; it passes only `"toolPermission": "request-review"` + `"deny": ["write_file(*)", "command(*)", "mcp(*)", "read_url(*)", "execute_url(*)"]` so file reads stay within the user's own `agy` settings (enabling fast local project & `~/.sbrain` reads as requested by the owner).
3. **Explicit delta vs. [cli-reply-coach-plan.md](file:///C:/Users/user/source/RTT/docs/cli-reply-coach-plan.md) (owner-informed & accepted):** Unlike Claude/Codex/Pi/OpenCode which hard-block web search, `agy 1.6.4` has no hard switch to disable built-in `search_web` and inherits user `read_file` rules for outside-workspace paths (such as `~/.sbrain`). To keep live replies fast and prevent unintended web searches, `Agent::Agy` appends `"Do not search the web."` to its stdin turn prompt.

---

## Part 2 — Modification Plan

### Expected Before vs. After

| Metric | Before (`v0.19.0`) | After (`v2`) |
|---|---|---|
| Supported CLI agents | 4 (Claude, Codex, Pi, OpenCode) | **5** (+ **Antigravity `agy`**) |
| Organization | 1 flat list of all sessions | **6 tabs:** `Seats \| Claude \| Codex \| Pi \| OpenCode \| Agy` |
| StackBite seats | Mixed into top of flat list after waiting for all CLIs | Dedicated **`Seats`** tab (~45–50 ms when no uncached agy/opencode seat) |
| Initial load (`Claude` / `Codex` / `Pi`) | ~2,200 ms warm / 5–15+ s cold | **~57 ms** (`Claude`), **~38 ms** (`Codex`), **~9 ms** (`Pi`) for Page 0 (25 rows) |
| Initial load (`Agy` / `OpenCode`) | `opencode` ALWAYS paid 738–1,586 ms on every `F6` | **0 ms** unless tab is visited; `Agy` ~450 ms once then **0 ms** cached |
| Older sessions reachability | All dumped upfront | **100% reachable via lazy loading** (25 rows/page via keyboard, wheel, or scrollbar drag) |
| Tab switch / `F6` reopen | Re-scans everything from scratch | **0 ms instant** from per-tab cache (`Seats` refreshes quietly; `r` refreshes active tab) |
| Search & Dropdown width | No search; O(2N) width scan per frame | Inline **`/` filter** + O(early-exit) exact single-pass width measure |

---

### Execution Waves (Compile-Green Base + Zero-Overlap Parallel W1 & W2 — `MF-1` Resolved)

```text
Base Commit (`rtt/cli-coach-v2-base`, compile-green `cargo check --workspace`):
  • Shared contracts + version bumps (`rtt-core`, `rtt-session-core`)
  • Minimal compile-green adapter stubs in `rtt-llm`, `rtt-session`, `rtt-tui` so W1 and W2 compile independently!
        ├── Wave 1 (`rtt/cli-coach-v2-w1`, parallel): owns ONLY `crates/rtt-llm/*` + `crates/rtt-session/*`
        └── Wave 2 (`rtt/cli-coach-v2-w2`, parallel): owns ONLY `crates/rtt-tui/*`
Integrator: merges W1 + W2, refreshes `Cargo.lock` for `rtt-llm`'s `time` workspace dep, runs full `fmt` + `clippy` + `cargo test --workspace`.
```

Note: `rtt-runtime/src/app.rs` (`SystemCliSessionLister::new`, `resolve_cli_session`) and `rtt-pipeline/src/engine.rs` (`ReplyBackend`) require zero changes.

---

### Base Commit (`rtt/cli-coach-v2-base`) — `MF-1` & `MF-2` Resolved

**Owned files:**
- [crates/rtt-core/src/lib.rs](file:///C:/Users/user/source/RTT/crates/rtt-core/src/lib.rs)
- [crates/rtt-core/src/llm.rs](file:///C:/Users/user/source/RTT/crates/rtt-core/src/llm.rs)
- [crates/rtt-core/src/notes.rs](file:///C:/Users/user/source/RTT/crates/rtt-core/src/notes.rs)
- [crates/rtt-session-core/src/lib.rs](file:///C:/Users/user/source/RTT/crates/rtt-session-core/src/lib.rs)
- Minimal compile-green adapter stubs (replaced cleanly by W1/W2 with zero overlap between W1 & W2):
  - `crates/rtt-llm/src/cli_reply.rs` (`Agent::Agy` `unimplemented!` / placeholder match arm)
  - `crates/rtt-llm/src/cli_sessions.rs` (`Agent::Agy` arm + `CliSessionLister::list_page` placeholder)
  - `crates/rtt-session/src/settings.rs` (`EmptyCliSessionLister::list_page` + `ListCliSessions`/`CliSessions` forwarding)
  - `crates/rtt-tui/src/{fake_backend.rs,screens/live/coach_panel.rs,screens/settings/mod.rs}` (minimal match updates to the new `ListCliSessions`/`CliSessions` payload)

**Size budget:** Core ~95 lines.

1. **`rtt-core` (`lib.rs`, `llm.rs`, `notes.rs`)**:
   - Bump `CONTRACT_VERSION` from `13` → `14` and update **both** pinned tests: `crates/rtt-core/src/lib.rs:213-214` (`contract_version_is_thirteen_and_speaker_and_clear_live_roundtrip` → `assert_eq!(CONTRACT_VERSION, 14)`) and `crates/rtt-core/src/notes.rs:584` (`assert_eq!(CONTRACT_VERSION, 14)`).
   - Re-export `CoachTab` and `CliSessionPage` in `crates/rtt-core/src/lib.rs`.
   - Add `CliAgentKind::Agy` (`as_str() -> "agy"`, `label() -> "Antigravity"`), update `ALL` to 5 items `[Claude, Codex, Pi, OpenCode, Agy]`, `default_tool_mode()` → `ReadOnly` for `Codex | Agy`, `supports_tool_mode()` → `!matches!((self, mode), (Self::Codex | Self::Agy, CliToolMode::NoTools))`, update `llm.rs:496-505` unit test (`!matches!(agent, CliAgentKind::Codex | CliAgentKind::Agy)`).
   - Define `CoachTab` (`#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]`):
     - Variants: `Seats`, `Claude`, `Codex`, `Pi`, `OpenCode`, `Agy`.
     - Methods: `ALL: [Self; 6]`, `label(self) -> &'static str` (`"Seats"`, `"Claude"`, `"Codex"`, `"Pi"`, `"OpenCode"`, `"Agy"`), `from_agent(CliAgentKind) -> Self`, `agent(self) -> Option<CliAgentKind>`, `prev(self) -> Self`, `next(self) -> Self` (wrapping).
   - Define `CliSessionPage` (`#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]`):
     ```rust
     pub struct CliSessionPage {
         pub tab: CoachTab,
         pub offset: usize,
         pub next_offset: usize,
         pub items: Vec<CliSessionCandidate>,
         pub total: usize,
         pub has_more: bool,
         pub problems: Vec<String>,
         /// Complete `(agent, session_id, role_title)` list of all alive StackBite seats,
         /// populated on `CoachTab::Seats` page 0 so TUI synchronizes `[SB]` badges across all tabs.
         #[serde(default, skip_serializing_if = "Option::is_none")]
         pub seat_tags: Option<Vec<(CliAgentKind, String, String)>>,
     }
     ```
   - Update `CliSessionLister`:
     ```rust
     pub trait CliSessionLister: Send + Sync {
         fn list_page(
             &self,
             tab: CoachTab,
             offset: usize,
             limit: usize,
             refresh: bool,
             cancel: &CancelToken,
         ) -> CliSessionPage;
     }
     ```
2. **`rtt-session-core/src/lib.rs`**:
   - Bump `SESSION_CONTRACT_VERSION` from `11` → `12` and update pinned assertions in both `defaults_match_contract` (`line 1648`) and `nt1_session_notes_settings_contract_roundtrip` (`line 1702`).
   - Re-export `CoachTab` and `CliSessionPage`.
   - Update `SettingsCommand::ListCliSessions { tab: CoachTab, offset: usize, limit: usize, refresh: bool }` and update its hand-written `fmt::Debug` implementation (`line 1051`).
   - Update `SettingsUpdate::CliSessions(CliSessionPage)` (satisfies existing `Debug, Clone, PartialEq, Serialize, Deserialize` derives).
3. **Pagination & Cache Invariants (binding across W1 and W2 — `MF-4` resolved)**:
   - `refresh == true` ALWAYS resets the effective starting offset to `0` and returns `page.offset = 0`.
   - When `refresh == false` and `offset > 0`, the backend reads from the **same cached tab snapshot** (including `Seats`!) without re-scanning or re-sorting.
   - `Seats` resolution **never replaces an already-populated `agy_rows` snapshot**: if `agy_rows` is `None`, it may populate it once; if `agy_rows` is already `Some(_)` and a new `agy` seat ID is missing, `Seats` queries `agy conversations list` into a local temporary lookup for that `Seats` call only, leaving the `Agy` tab's pagination snapshot untouched.
   - If a user abandons an in-flight `refresh == true` request for tab `X` (by switching tabs or closing the picker before its response arrives), TUI drops `coach_cache[X]` so the next visit to tab `X` cleanly restarts from `offset = 0` (`refresh: false`), preventing an old TUI cursor from ever mixing with a replaced backend snapshot.
   - If `offset >= snapshot.len()`, return empty `items`, `next_offset = snapshot.len()`, `total = snapshot.len()`, `has_more = false` (never out-of-bounds).
   - For file-based tabs, `next_offset` is the actual cursor advanced across every visited path (including corrupt/skipped files), and `has_more = next_offset < total`.
   - Refresh failure (empty items + error/problem when a prior snapshot exists) preserves both the backend snapshot and TUI cache rather than wiping them.
4. **Base gate:** `cargo check --workspace && cargo test -p rtt-core -p rtt-session-core`.

---

### Wave 1 — `agy` Adapter + Lazy Paginated Per-Tab Discovery (`rtt/cli-coach-v2-w1`)

**Owned files (zero overlap with W2):**
- [crates/rtt-llm/Cargo.toml](file:///C:/Users/user/source/RTT/crates/rtt-llm/Cargo.toml)
- [crates/rtt-llm/src/cli_reply.rs](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_reply.rs)
- [crates/rtt-llm/src/cli_sessions.rs](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/cli_sessions.rs)
- [crates/rtt-session/src/settings.rs](file:///C:/Users/user/source/RTT/crates/rtt-session/src/settings.rs)
- [crates/rtt-session/tests/settings_tests.rs](file:///C:/Users/user/source/RTT/crates/rtt-session/tests/settings_tests.rs)

**Size budget:** Core ~225 lines (stop line `3 × N = 675` non-test lines).
**Verification gate:** `cargo test -p rtt-core -p rtt-llm -p rtt-session-core -p rtt-session && cargo clippy -p rtt-core -p rtt-llm -p rtt-session-core -p rtt-session --all-targets -- -D warnings`.

#### W1.1 `agy` Execution & Streaming (`crates/rtt-llm/src/cli_reply.rs`)
1. Add `AGY_READONLY_SETTINGS` (no `read_file(*)` allow!):
   ```rust
   const AGY_READONLY_SETTINGS: &str = r#"{"toolPermission":"request-review","permissions":{"deny":["write_file(*)","command(*)","mcp(*)","read_url(*)","execute_url(*)"]}}"#;
   ```
2. Update `check_mode(agent, mode)` error message to use `agent.label()` instead of hardcoded `"Codex CLI"`.
3. Add `Agent::Agy` branch in `turn_spec`:
   - `spec.args(&["--conversation", id, "--input-format", "stream-json", "--output-format", "stream-json", "--disable-slash-commands", "--settings", AGY_READONLY_SETTINGS])`.
   - `spec.cwd = cwd.clone()` (`None` or StackBite-supplied `Some(dir)`).
4. In `ReplyRouter::suggest_with_backend`, format stdin for `Agent::Agy`:
   - Take `format_cli_reply_stdin(req, *tool_mode)` + `"Do not search the web.\n"` and serialize as one NDJSON line:
     `format!("{}\n", serde_json::json!({ "event": "user", "message": { "content": prompt } }))`.
5. In `Turn::event`:
   - For `Agent::Agy`, dispatch on `v["event"].as_str()`:
     - `"step_update"` when `v["step_update"]["step_type"] == "agent_response"` → emit `v["step_update"]["text_delta"].as_str()`.
     - `"result"` → `self.failed |= v["result"]["status"] != "SUCCESS"; self.completed = true; self.answer = v["result"]["response"].as_str().unwrap_or_default().into();`.
6. In `stderr_hint`: match `"conversation not found"` alongside `"session not found"` and `"authentication required"` alongside `"auth" | "login"`.
7. Add unit tests for `Agy`: argv + `--settings` (asserting no `read_file(*)` in `allow`, all 5 `deny` rules present), NDJSON stdin encoding (multiline, leading `-`, `"Do not search the web."`), streaming `step_update` + `result` (`SUCCESS`, `ERROR`, empty response, missing `result`), and `NoTools` rejection.

#### W1.2 Lazy Paginated `DiscoveryCache` + `agy` Discovery + `Seats` Tab (`crates/rtt-llm/src/cli_sessions.rs`, `crates/rtt-llm/Cargo.toml`)
1. Add `time = { workspace = true, features = ["local-offset"] }` to `crates/rtt-llm/Cargo.toml` (already in workspace `Cargo.lock`; integrator refreshes `Cargo.lock` dependency list for `rtt-llm`).
2. Add lightweight `Mutex<DiscoveryCache>` inside `SystemCliSessionLister` (never held across I/O or subprocess calls!):
   - `file_index: HashMap<Agent, Vec<(PathBuf, u64)>>` — `stat`-only newest-first index for `Claude`, `Codex`, `Pi`.
   - `codex_index: Option<HashMap<String, (String, u64)>>` — cached `.codex/session_index.jsonl` lookup.
   - `agy_rows: Option<Vec<Row>>` — cached `agy conversations list` rows (`active` first, then newest-first).
   - `opencode_rows: Option<Vec<Row>>` — cached `opencode` rows across case-normalized unique dirs (newest-first).
   - `seat_rows: Option<Vec<Row>>` — cached `Seats` snapshot (keeps `offset > 0` consistent with `offset == 0`!).
   - `alive_cwds: Option<Vec<PathBuf>>` — cached alive StackBite seat working directories collected **before** provider/session-ID filtering (`MF-5`).
   - `seat_tags: HashMap<(Agent, String), String>` — cached `(agent, id) -> role_title`.
3. **Separate StackBite seat discovery helper (`collect_stackbite_seats` — `MF-5` resolved):**
   - When `in_room`, runs `stackbite-room seats --output json` and returns `(alive_cwds, exact_seats, problems)`:
     - `alive_cwds`: collects `seat["cwd"]` from **all** `is_alive == true` seats before filtering provider/session ID (preserving `v0.19.0` OpenCode workspace coverage).
     - `exact_seats`: alive seats with recognized `detected_provider` (`Agent::parse`) and either:
       1. Valid `provider_session_id` (non-empty, not starting with `"room:"`, passing `validate_target`), OR
       2. Strict current-seat `agy` match: `agent == Agent::Agy`, `provider_session_id` absent/empty, BOTH `seat["seat_key"]` and `env("STACKBITE_SEAT_KEY")` present, non-empty, and equal, AND `env("ANTIGRAVITY_CONVERSATION_ID")` non-empty, not starting with `"room:"`, and passing `validate_target`.
4. **Per-tab `list_page(tab, offset, limit, refresh, cancel)` behavior:**
   - Normalize `let offset = if refresh { 0 } else { offset };` (`MF-4`).
   - **`CoachTab::Claude | Codex | Pi`**:
     - If `refresh || file_index[agent].is_none()`: `walk_dated(root, depth, cancel)` (`stat`-only, sorted desc by `mtime_ms`; for Codex also load `session_index.jsonl`). Only replace cache on non-cancelled success.
     - Iterate `index[offset.min(total)..]` with cursor tracking every visited path (including skipped/corrupt files), stopping once `items.len() == limit` or `cursor == total`.
     - Stamp cached `seat_tags` (`stackbite_seat = Some(role)` without overwriting folder `safe_label`).
     - Return `CliSessionPage { tab, offset, next_offset: cursor, items, total, has_more: cursor < total, problems }`.
   - **`CoachTab::Agy`**:
     - Parse `agy conversations list --sort age --limit 0` from **bottom to top** via regex `^(\S+)\s+(?:[0-9.]+\s+\S+)\s+(\d{4}-\d{2}-\d{2})\s+(\d{2}:\d{2})\s+(\S+)\s+(.*)$`.
     - Convert local `YYYY-MM-DD HH:MM` using `time::UtcOffset::local_offset_at(approx_dt)` (fallback `current_local_offset()` → `UTC`, injectable offset hook for deterministic unit tests so past DST dates are accurate!).
     - `safe_label`: 8-char ID prefix (never the title/prompt!), `cwd: None`, `title = ""` for `"(untitled)"` / `"-"`.
     - For `list_page`: sort cached `agy_rows` by `(status != "active", Reverse(updated_ms))` and slice `offset..(offset + limit).min(total)`. Preserve prior `agy_rows` if a refresh fails.
   - **`CoachTab::OpenCode` (`MF-5` + `MF-6` resolved)**:
     - Only runs when `OpenCode` tab is visited (or an OpenCode seat exists).
     - When `in_room`, ensures `alive_cwds` is populated (calling `collect_stackbite_seats` if not cached or `refresh == true`) so OpenCode searches `current_dir` + all alive seat dirs even if `OpenCode` is visited before `Seats`.
     - Deduplicate dirs via Windows case-folded canonical `dir_key()`.
     - **Adaptive unlimited listing (`MF-6`)**: start with `const OPENCODE_INITIAL_LIMIT: usize = 1_000;` (`-n 1000`); inspect the **raw JSON array length before `filter_map(open_row)`**, and if `raw_array.len() >= requested_n`, double `requested_n` (`requested_n.saturating_mul(2)`) and re-query until `raw_array.len() < requested_n` (guaranteeing 100% session discovery with zero arbitrary ceiling).
     - Query unique dirs in parallel (`std::thread::scope`), dedup by `session_id`, sort newest-first, cache in `opencode_rows` (preserving prior cache on refresh failure), and paginate `offset..end`.
   - **`CoachTab::Seats` (`MF-4` + `MF-5` resolved)**:
     - If `!in_room`: return empty `CliSessionPage` with `seat_tags: Some(Vec::new())` immediately (**0 ms**).
     - If `!refresh && seat_rows.is_some()`: paginate directly from cached `seat_rows` snapshot (consistent across pages; include `seat_tags: Some(...)` only on `offset == 0`).
     - Otherwise: call `collect_stackbite_seats`. Resolve exact seat metadata in parallel across agents:
       - Claude / Codex / Pi: check filename-matching paths FIRST (`<id>.jsonl`, `*-<id>.jsonl`, `*_<id>.jsonl`) and verify parsed header `session_id == id`; for any unresolved IDs in an agent, run **one** single-pass header scan per agent (never re-scanning per seat!).
       - OpenCode: `opencode session export --standalone <id>`.
       - Agy: look up in cached `agy_rows`. If `agy_rows` is `None`, load and populate `agy_rows` once. If `agy_rows` is already `Some(_)` and any alive `agy` seat ID is missing, query `agy conversations list --sort age --limit 0` into a **local temporary lookup** for this `Seats` call only — **do NOT replace `cache.agy_rows`** (`MF-4`).
     - Stamp `safe_label = role_title`, `stackbite_seat = Some(role_title)`, `cwd = seat_cwd.or(row.cwd)`, sort newest-first, update `seat_rows` + `seat_tags` + `alive_cwds`, paginate `offset..end`, and populate `page.seat_tags = Some(all_alive_seat_tags)` on `offset == 0` so TUI receives the **complete** live seat tag list even when >25 seats exist (`MF-5`).
5. **CLI startup `resolve_cli_session()`**:
   - Fast filename-first ID lookup with verified header ID for Claude/Codex/Pi.
   - `Agent::Agy`:
     - `SessionSelector::Id(id)`: exact match from `agy conversations list --sort age --limit 0` (attaches validated caller `cwd` if provided).
     - `SessionSelector::Last`: if `cwd.is_some()`, return `cli_error("Antigravity sessions do not expose working directories. Pass --reply-session <id> or omit --reply-cwd.")`; otherwise return the **last valid row of original `--sort age` output** (before `active`-first re-sorting, avoiding minute-level tie distortion!).
6. **`rtt-session/src/settings.rs`**:
   - Forward `SettingsCommand::ListCliSessions { tab, offset, limit, refresh }` through `WorkerJob::ListCliSessions` → `lister.list_page(tab, offset, limit, refresh, &cancel)` → `SettingsUpdate::CliSessions(page)`.
   - Keep `generation` + `CancelToken` cancellation on new requests and `SettingsCommand::Cancel`.
7. **Unit tests (`cli_sessions.rs`, `settings_tests.rs`)**:
   - Multi-page `stat`-first pagination (including corrupt files advancing `next_offset`, out-of-bounds offset clamp, `refresh: true` resetting `offset = 0`, 100% reachability of all 65 Codex sessions across pages of 25).
   - Dedicated `Seats` tab (exact live IDs across all 5 agents, strict `STACKBITE_SEAT_KEY` + `ANTIGRAVITY_CONVERSATION_ID` match rejecting mismatched/empty keys & `room:`, new `agy` seat triggering single `agy_rows` refresh, single-pass fallback for non-matching filenames).
   - `agy conversations list` parsing (tail-first order, `active` before `idle` in picker vs original tail for `Last`, DST-aware local offset, `(untitled)`, `safe_label` privacy, `resolve(Agy, Last, Some(cwd))` error).
   - OpenCode Windows case-insensitive dir dedup, alive `cwd` collection when visited before `Seats`, and adaptive `-n` doubling when `returned.len() == requested_n` (updating `cli_sessions.rs:880-890`).
   - `settings_tests.rs` updated for `list_page` + generation cancellation across tab switches.

---

### Wave 2 — CLI Flag, 6-Tab Lazy-Loading CoachPicker, Cache, `/` Filter & Dropdown Fix (`rtt/cli-coach-v2-w2`)

**Owned files (zero overlap with W1):**
- [crates/rtt-tui/src/cli.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/cli.rs)
- [crates/rtt-tui/src/hit.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/hit.rs)
- [crates/rtt-tui/src/fake_backend.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/fake_backend.rs)
- [crates/rtt-tui/src/screens/live/coach_panel.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/live/coach_panel.rs)
- [crates/rtt-tui/src/screens/settings/dropdown.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/dropdown.rs)
- [crates/rtt-tui/src/screens/settings/keys.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/keys.rs)
- [crates/rtt-tui/src/screens/settings/mod.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/mod.rs)
- [crates/rtt-tui/src/screens/settings/mouse.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/mouse.rs)
- [crates/rtt-tui/src/screens/settings/render.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/screens/settings/render.rs)
- [crates/rtt-tui/src/state/mod.rs](file:///C:/Users/user/source/RTT/crates/rtt-tui/src/state/mod.rs)
- Tests in `crates/rtt-tui/src/screens/live/tests.rs` & `crates/rtt-tui/src/screens/settings/tests.rs`

**Size budget:** Core ~190 lines (stop line `3 × N = 570` non-test lines).
**Verification gate:** `cargo test -p rtt-tui && cargo clippy -p rtt-tui --all-targets -- -D warnings`.

#### W2.1 CLI `--reply-agent agy` (`crates/rtt-tui/src/cli.rs`)
- Update `--reply-agent` help/error strings (`api, claude, codex, pi, opencode or agy`) and generalize `--reply-tools` help/error (`cli.rs:174,445`) to use `agent.label()` instead of hardcoded `"Codex"`.
- Add unit tests confirming `--reply-agent agy` defaults to `ReadOnly` and rejects `--reply-tools no-tools`.

#### W2.2 6-Tab Bar, Per-Tab Cache, Seats Sync & Lazy Scroll Loading (`coach_panel.rs`, `hit.rs`, `state/mod.rs`, `settings/*`)
1. **Tab bar (`CoachTab::ALL`):** `Seats  Claude  Codex  Pi  OpenCode  Agy` (39 cols — 1 line even at 52 cols).
   - Active tab highlighted in `theme.primary_bold()`, inactive tabs in `theme.muted()`.
   - Add `HitTarget::CoachPickerTab(CoachTab)`; register exact rendered `(x, y, w, 1)` rect per tab in BOTH Live `render_panel` and Settings `render_active_dropdown`; add `HitTarget::CoachPickerTab(_)` to BOTH modal hit allowlists (`state/mod.rs:731` Live + Settings mouse dispatch `state/mod.rs:855` / `settings/mouse.rs`) (`MF-9`).
   - Keybindings in `SETTINGS_DROPDOWN_BINDINGS`:
     - `CoachPrevTab`: `KeyCode::Left` (`NoCtrlAlt`), `KeyCode::BackTab` (`Any`), `KeyCode::Tab` (`ShiftNoCtrlAlt`).
     - `CoachNextTab`: `KeyCode::Right` (`NoCtrlAlt`), `KeyCode::Tab` (`NoCtrlAltNoShift`).
     - `CoachFilter`: `KeyCode::Char('/')` (`NoCtrlAlt`).
     - In `perform_dropdown`, return `(false, TuiAction::None)` for coach-only actions (`CoachPrevTab`, `CoachNextTab`, `CoachFilter`, `CoachTools`, `CoachRefresh`) **before** clearing `scroll_pinned`.
2. **Default tab on `open_coach()`**:
   - Reopen → `last_coach_tab`. First open: `CoachTab::from_agent(agent)` if active backend is `CliSession`, else `CoachTab::Seats`.
3. **Per-tab cache, unified request helper, cancellation & full `seat_tags` sync (`MF-4` + `MF-5` + Suggestion 1 resolved)**:
   - `TuiState` holds:
     - `coach_cache: HashMap<CoachTab, CachedCoachTab>` (`sessions`, `next_offset`, `total`, `has_more`, `problems`)
     - `known_seat_tags: HashMap<(CliAgentKind, String), String>` (authoritative complete live seat tags from `Seats` page 0)
     - `last_coach_tab: Option<CoachTab>`
   - `CoachPickerState` tracks `pending_request: Option<(CoachTab, usize, bool /* refresh */)>`.
   - **Unified request helper `request_page(tab, offset, refresh)`** used by `open_coach`, tab switch, `r` refresh, and `maybe_load_more`: ALWAYS sets `loading = true`, `pending_request = Some((tab, offset, refresh))`, arms spinner tick, and returns `TuiAction::Settings(SettingsCommand::ListCliSessions { tab, offset, limit: 25, refresh })`.
   - **Cancelling an in-flight request (`cancel_pending_request`)**: on switching to a cached tab or closing the picker while `pending_request` is `Some((prev_tab, _, was_refresh))`, clear `loading`/`pending_request`, if `was_refresh` drop `coach_cache.remove(&prev_tab)` (so next visit to `prev_tab` starts cleanly at `offset = 0` — `MF-4`), and emit `TuiAction::Settings(SettingsCommand::Cancel)`.
   - Switching to an **uncached** CLI tab cancels any prior in-flight refresh cleanly (dropping `coach_cache[prev_tab]` if `was_refresh`), then calls `request_page(tab, 0, false)`.
   - Switching to a **cached** CLI tab displays immediately (**0 ms**) and calls `cancel_pending_request` if `loading == true`.
   - Opening **`Seats`** tab hydrates from cache (0 ms) AND calls `request_page(CoachTab::Seats, 0, true)`.
   - Pressing **`r`** calls `request_page(active_tab, 0, true)`.
   - `apply_page(page)`:
     - Require `pending_request.is_some_and(|(t, off, _)| t == page.tab && off == page.offset)`; ignore stale mismatches.
     - Always clear `loading = false` and `pending_request = None`.
     - If `page.tab == CoachTab::Seats && page.offset == 0`, and `let Some(tags) = page.seat_tags`: replace `self.known_seat_tags` with the complete authoritative map from `tags`, and immediately re-stamp `stackbite_seat` across **every** cached CLI tab in `self.coach_cache` (without overwriting folder `safe_label`) (`MF-5`).
     - If `page.offset == 0`:
       - When `page.items.is_empty() && !page.problems.is_empty()` and a non-empty `coach_cache[page.tab]` already exists: preserve existing cached sessions, update `problems`.
       - Otherwise (successful `offset == 0` response): replace `coach_cache[page.tab]` with the fresh page (applying `self.known_seat_tags` to every non-`Seats` candidate so tabs visited **after** `Seats` also get exact `[SB]` badges!).
     - If `page.offset > 0`: apply `self.known_seat_tags` to new non-`Seats` items, append to `coach_cache[page.tab]` (dedup by `(agent, session_id)`), update `next_offset`, `total`, `has_more`, preserve `selected` and `scroll_top`.
4. **Automatic lazy loading across ALL scroll inputs (`MF-8` resolved)**:
   - Shared helper `maybe_load_more()` checks **both** selection and viewport-bottom reach:
     ```rust
     let near_end = self.rows.is_empty()
         || self.selected.saturating_add(5) >= self.rows.len()
         || self.scroll_top.saturating_add(self.viewport) >= self.rows.len();
     ```
     and triggers `request_page(active_tab, next_offset, false)` when `!loading && has_more && near_end`.
   - Wired to: `MoveDown`, `PageDown`, `Last`, **Settings mouse wheel (`wheel_settings_list` returns the first non-`None` `TuiAction` instead of discarding `_`)**, and **Settings scrollbar drag (`ScrollTarget::SettingsList` routes `CoachPicker` through `coach_scroll_to_top(target_top, sb.viewport_h, sb.rect.height)`)**:
     - When `sb.rect.height <= 1` (52×16 single-row scrollbar where `scrollbar_scroll_top` returns `0`), CoachPicker advances to the bottom of loaded rows (`rows.len().saturating_sub(1)`) so `scroll_top + viewport >= rows.len()` holds and triggers `maybe_load_more()` cleanly (keeping shared `scrollbar_scroll_top()` unchanged for other lists!).
5. **Data-driven tool mode checks & narrow footer compaction (Suggestion 2):**
   - Replace all 4 hardcoded `CliAgentKind::Codex` checks in `coach_panel.rs` with `agent.supports_tool_mode(CliToolMode::NoTools)` / `agent.default_tool_mode()`.
   - When available footer width `< 46` (e.g. 52×16 Settings = 42 cols), render compact status line (`Read-only (Antigravity) · 25/1601` / `No tools · 25/1582`) so both tool mode and lazy-load progress remain visible without truncation.

#### W2.3 Explicit Row Mapping & Inline `/` Filter (`MF-7` Resolved)
1. **Explicit `CoachRowTarget` mapping (`coach_panel.rs`)**:
   - `enum CoachRowTarget { Api, Session(usize) }` stored in `visible_targets: Vec<CoachRowTarget>` in lockstep with `rows: Arc<[DropdownItem]>`.
   - `session(row)`, `apply_selection()`, `effective_tool_mode()`, `accent_seat()`, mouse row clicks, and `CoachTools` ALL resolve through `visible_targets.get(row)` (never assuming `row 0 == Api`!).
   - When `rows.is_empty()` (0 filter matches): `Confirm` (`Enter`) is a no-op `(false, TuiAction::None)` (never saves `ReplyBackend::Api`!); `MoveDown` / `PageDown` still runs `maybe_load_more()` when `has_more && !loading`.
2. **Unified `handle_coach_key(key)` before `keymap::lookup`**:
   - Called from BOTH `KeyContext::LiveCoachPanel` (`state/mod.rs:1575`) and `handle_settings_key` for `SettingsSubView::CoachPicker(_)` (`settings/keys.rs:841`).
   - When `filtering == true`:
     - Handle `KeyCode::Backspace` and plain printable `KeyCode::Char(ch)` (no `Ctrl`/`Alt`) **before** `keymap::lookup`, so `r`, `t`, `q`, `/` all edit `filter`.
     - `KeyCode::Esc` clears `filter` and exits filter mode (second `Esc` closes picker).
     - `Enter`, `↑`, `↓`, `PgUp`, `PgDn`, `Home`, `End` navigate/confirm filtered results.
     - `SettingsTabState::is_text_input()` returns `true` when `CoachPicker` has `filtering == true` (`q` types `'q'`, while `F1` still closes Settings popup).
   - Switching tabs clears an active filter cleanly.

#### W2.4 Narrow 52×16 Layout, `[SB]` Accent Coords & Exact O(Early-Exit) Dropdown Width (`MF-9` + Suggestion Resolved)
1. **`DropdownPlacement::item_rect` (`dropdown.rs`, `settings/render.rs`)**:
   - Store `pub item_rect: Rect` on `DropdownPlacement` so Settings `[SB]` accent highlighting (`settings/render.rs:444-455`) paints at `placement.item_rect.y + offset` (never misaligned by the 1-line tab header!).
2. **52×16 narrow-screen guarantee (`dropdown.rs:256-260`, `coach_panel.rs:286-339`)**:
   - In `dropdown.rs`, when `rem_h >= 2 && !wrapped_footer.is_empty()`, cap `min_item_rows = (view.items.len().clamp(1, 3) as u16).min(rem_h - 1)` so 52×16 (`rem_h = 2` below the tab header) guarantees **1 visible item row + 1 footer row** (tool mode + progress counter) instead of dropping the footer.
   - In Live `render_panel`, use `header = usize::from(area.height > 2)`, `footer = usize::from(area.height > 1)`, `problem = usize::from(!p.problems.is_empty() && area.height > 3)`, and saturating subtraction for `count`.
3. **Exact single-pass early-exit `measure_dropdown_width` (`dropdown.rs:324-361`)**:
   - Include `header` width (covering the 39-col tab bar!) plus independent `max_label_w` and `max_detail_w` (over non-empty details) accumulators, computing `if has_detail { max_label_w + 3 + max_detail_w } else { max_label_w }` and returning `max_width` immediately once `content_w >= max_width.saturating_sub(4)` (mathematically identical to the two-pass formula, zero scroll jitter).
4. **Realistic `fake_backend.rs` + TUI tests (`live/tests.rs`, `settings/tests.rs`)**:
   - Update `FakeSettingsBackend` (`fake_backend.rs:1210`) to filter by `tab` and paginate by `(offset, limit)`.
   - Update `settings/tests.rs:753-779` for the 25-item page boundary and add tests covering: 6-tab switching & clicks, cached tab switch cancelling in-flight requests, Seats→CLI `[SB]` tag sync, `/` filter (zero-match `Enter` no-op, `r`/`t`/`q` typing, `Esc` two-step), Settings mouse wheel & scrollbar drag prefetch, 52×16 narrow render + `[SB]` accent y-coord, and `Agy` Read-only UI behavior.

---

## Part 3 — Anti-Defensive-Build Audit

### Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `CliAgentKind::Agy` rejects `NoTools` (`check_mode`, `save_reply_backend`, `cli.rs`) | Runs `--reply-agent agy --reply-tools no-tools` or presses `t` on an Antigravity row | Plain error / fixed `"Tools: Read-only (Antigravity)"` (§3 security baseline — `agy 1.6.4` cannot hard-block `search_web`). |
| `resolve(Agy, Last, Some(cwd))` explicit error | Runs `rtt --reply-agent agy --reply-session last --reply-cwd <dir>` | Plain error explaining Antigravity does not expose working directories and to pass `--reply-session <id>` or omit `--reply-cwd`. |
| `agy` `safe_label` uses 8-char ID prefix (or StackBite `role_title`), never `title` | Selects a non-seat Antigravity session and persists `reply_backend` to `config.json` | Safe short ID in status bar and `config.json`; private titles are never persisted (§3 privacy baseline). |
| Current-seat `ANTIGRAVITY_CONVERSATION_ID` requires equal non-empty `seat_key == STACKBITE_SEAT_KEY` + valid ID | Runs RTT inside a manual shell `agy` StackBite seat where `provider_session_id` is `null` | Exact current `agy` seat appears in `Seats` tab without ever binding another seat (§3 identity check). |
| `Cancel` on cached tab switch + `pending_request (tab, offset)` match + preserve cache on failed refresh | Switches tabs rapidly mid-load or refreshes during a transient CLI error | Abandoned worker stops cleanly; stale responses cannot corrupt another tab; existing rows remain usable while the error shows. |
| `CoachRowTarget` explicit mapping & 0-match `Enter` no-op | Filters a tab to a query with 0 matches and presses `Enter` | Nothing changes (never accidentally overwrites coach with `API`). |

### Left Out, and the Result

| Left Out | Result for the User |
|---|---|
| Reading `agy`'s internal `conversation_summaries.db` via SQLite | Zero new native C/SQLite crates (`rusqlite`) in `Cargo.lock`; uses documented `agy conversations list` CLI cached per run (~450 ms once, then 0 ms). |
| Full-disk grep across unparsed files on `/` filter keystrokes | `/` filters loaded pages in 0 ms without re-triggering RC-1; pressing `↓`/`PgDn` loads additional pages on demand (~2 ms/page). |
| Background periodic polling / filesystem watcher | Zero idle CPU/disk burn; `Seats` refreshes on open and any tab refreshes on `r`. |
| Keeping a legacy `CliSessionLister::list()` wrapper alongside `list_page()` | Single clean trait method across all callers; zero dead compatibility layer. |

---

## Part 4 — Verification Plan

1. **Automated checks:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
2. **Real-machine latency & completeness check (on this Windows PC):**
   - Measure `SystemCliSessionLister::list_page` across all 6 tabs and verify paging reaches `final_page.next_offset == final_page.total && !final_page.has_more` with zero valid sessions dropped across page boundaries (accounting for any skipped corrupt files on disk):
     - `Seats` Page 0 (~45 ms without uncached agy/opencode seat)
     - `Claude` Page 0 (< 100 ms), Page 1 (< 10 ms), all pages reachable
     - `Codex` Page 0 (< 80 ms), Page 1 (< 10 ms), all pages reachable
     - `Pi` Page 0 (< 30 ms), all pages reachable
     - `Agy` Page 0 (~500 ms once), Page 1 (< 2 ms), all pages reachable
     - Confirm `OpenCode` takes `0 ms` when unvisited.
3. **Real `agy` live smoke & permission check:**
   - Run one disposable `agy` conversation turn via RTT (`ReplyRouter` / `rtt --reply-agent agy --reply-session <temp_id>`), verify streaming `text_delta` + `result`, verify `write_file`, `run_command`, `mcp`, and URL access are hard-denied under `AGY_READONLY_SETTINGS`, then delete the disposable conversation with `agy conversations clean --yes <temp_id>`.

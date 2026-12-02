# W1 — TLS Platform Verification (`tls`)

Goal: Switch `rtt-llm` HTTPS certificate verification from bundled `webpki-roots` to Windows OS verification via `ureq`'s `platform-verifier` feature (`RootCerts::PlatformVerifier`).
Size: core about 8 lines; stop and report if production code changes pass 24 lines (tests and `Cargo.lock` excluded).
Don't: add config keys, environment variable readers, skip-verification flags, `native-tls`, fallback verifiers, or changes outside your owned paths; no states, receipts, or limits the request did not set.
Done when: `TLS-1` through `TLS-4` are implemented, `scripts/check.ps1` passes, `cargo build --release -p rtt-tui` and `scripts/check-imports.ps1 target/release/rtt.exe` pass, and `reports/W1-tls.md` is written and committed on `rtt/w1-tls`.
Objections: one section in `reports/W1-tls.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (note: your owned paths below supersede the older W0-W4 table in `COMMON.md`).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/tls-plan.md`.
4. `crates/rtt-llm/src/transport.rs`.

## Workspace & Git Rules

- Work only in `.worktrees/w1` on branch `rtt/w1-tls`.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or make live external LLM/network calls during tests.
- Commit format: `w1: <summary>`.

## Owned Paths

- `Cargo.toml` (only the `ureq` dependency line under `[workspace.dependencies]`)
- `Cargo.lock`
- `crates/rtt-llm/src/transport.rs`
- `README.md` (only the single English sentence in `## Supported providers`)
- `reports/W1-tls.md`

Do not modify any other file.

## Tasks

### TLS-1: Enable `ureq` `platform-verifier` feature
- In root `Cargo.toml` under `[workspace.dependencies]`, change:
  `ureq = "3.5.2"`
  to:
  `ureq = { version = "3.5.2", features = ["platform-verifier"] }`
- Update `Cargo.lock` via Cargo (verify only `rustls-platform-verifier` and its Windows deps are added; `windows-sys`, `rustls`, `log` should be reused).

### TLS-2: Configure `RootCerts::PlatformVerifier` in `build_agent()`
- In `crates/rtt-llm/src/transport.rs`, import `ureq::tls::{RootCerts, TlsConfig}` and configure `.tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())` on `Agent::config_builder()` inside `build_agent()`.
- Preserve `.http_status_as_error(false)`, `.max_redirects(0)`, `.proxy(None)`, `.timeout_connect(Some(connect_timeout))`, `CancellableConnector`, and `RustlsConnector` unchanged.
- Update the doc comment on `build_agent()` concisely if appropriate.

### TLS-3: Add offline unit tests in `crates/rtt-llm/src/transport.rs`
Add a `#[cfg(test)] mod tests` block in `crates/rtt-llm/src/transport.rs` covering:
1. `build_agent_uses_platform_verifier_with_verification_enabled`: builds an `Agent` via `build_agent(...)`, inspects `agent.config().tls_config()`, and asserts `matches!(tls.root_certs(), RootCerts::PlatformVerifier)`, `matches!(tls.provider(), TlsProvider::Rustls)`, `tls.use_sni()`, and `!tls.disable_verification()`.
2. `build_agent_initializes_platform_verifier_on_https_connect`: binds a loopback `TcpListener` on `127.0.0.1:0` that accepts one connection and immediately drops it (EOF), calls `agent.get(&format!("https://127.0.0.1:{}", addr.port())).call()`, and asserts it returns an `Err(_)` (not a panic) — exercising `RustlsConnector::get_cached_config()` and `rustls_platform_verifier::Verifier::new(...)` at runtime offline.

### TLS-4: Update `README.md`
- Under `## Supported providers` in `README.md`, add one concise English sentence noting that HTTPS certificate verification uses the Windows certificate store (including enterprise root and intermediate CAs). Keep it ASCII/English so `scripts/check-hangul.mjs` stays clean.

## Verification

Run and record exact output in `reports/W1-tls.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `cargo build --release -p rtt-tui`
3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe`
4. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W1-tls.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 8, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table (`None` is expected).
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results (including `check-imports.ps1` DLL list and `Cargo.lock` newly added crates).

Commit your work on `rtt/w1-tls` and notify the coordinator via `stackbite-room report --to <coordinator-seat>`.

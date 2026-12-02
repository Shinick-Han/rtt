# W1 Completion Report — TLS Platform Verification (`tls`)

Done: `TLS-1` through `TLS-4` are implemented and verified on branch `rtt/w1-tls` in `.worktrees/w1`.

Core: estimated 8, actual 7. Added: code 9 lines (plus `README.md` 1 line and `Cargo.lock` 103 lines), tests 35 lines.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| None | - | - |

## Left out, and the result

- **Custom CA bundle (`ca_file` / `SSL_CERT_FILE`)**: left out; users rely on the Windows certificate store (Current User or Local Machine) instead of pointing to a PEM file.
- **Skip TLS verification flag (`disable_verification`)**: left out; connections to untrusted certificates fail rather than bypassing TLS validation.
- **`native-tls` (Schannel) replacement**: left out; `ureq` keeps `RustlsConnector` and `CancellableConnector` unchanged while delegating certificate verification to Windows CryptoAPI via `rustls-platform-verifier`.
- **Proxy configuration changes (`.proxy(None)`)**: left out; `build_agent()` keeps `.proxy(None)` per `C-SEC-3`.

## For the owner

- Observation (`Cargo.lock:2032`, `docs/tls-plan.md:26`): `rustls-platform-verifier 0.7.1` links against `windows-sys 0.52.0` (already present in `Cargo.lock` alongside `0.61.2`) rather than `0.61.2`, so `windows-sys`, `rustls 0.23.46`, and `log 0.4.35` were all reused with no new Windows crates added. Cargo's platform-independent lockfile also recorded 9 non-Windows target-gated transitive crates (`core-foundation`, `core-foundation-sys`, `openssl-probe`, `rustls-native-certs`, `rustls-platform-verifier-android`, `schannel`, `security-framework`, `security-framework-sys`, `webpki-root-certs`); none of those 9 compile on `x86_64-pc-windows-msvc`.
- Live corporate leaf-only gateway validation and the `#[ignore]` public HTTPS price test (`pt_live_fetch_public_prices_contains_gpt_4o_mini`) were left unrun in this worker per the offline test rule and `docs/tls-plan.md:72`.

## Verification

Build output path: `C:\Users\user\source\RTT\.worktrees\w1\target\release\rtt.exe`

### 1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`

Exit code: `0`

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
  (Workspace totals: 1057 passed, 0 failed, 17 ignored)
  (rtt-llm unit tests: 34 passed, including:
     transport::tests::build_agent_uses_platform_verifier_with_verification_enabled ... ok
     transport::tests::build_agent_initializes_platform_verifier_on_https_connect ... ok)
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.2
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 173 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

### 2. `cargo build --release -p rtt-tui`

Exit code: `0`

```text
Finished `release` profile [optimized] target(s) in 1m 19s
```

### 3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe`

Exit code: `0` (no dynamic VC++ CRT DLLs imported)

```text
ADVAPI32.dll
api-ms-win-core-handle-l1-1-0.dll
api-ms-win-core-synch-l1-2-0.dll
api-ms-win-core-winrt-error-l1-1-0.dll
bcrypt.dll
bcryptprimitives.dll
combase.dll
crypt32.dll
dwmapi.dll
KERNEL32.dll
mmdevapi.dll
ntdll.dll
ole32.dll
oleaut32.dll
propsys.dll
user32.dll
ws2_32.dll
```

### 4. `Cargo.lock` newly added crates & Windows dependency tree

Added to `Cargo.lock` (10 entries):
- `rustls-platform-verifier v0.7.1` (compiled on Windows)
- Non-Windows target-gated transitive entries (not compiled on Windows):
  - `core-foundation v0.10.1`
  - `core-foundation-sys v0.8.7`
  - `openssl-probe v0.2.2`
  - `rustls-native-certs v0.8.5`
  - `rustls-platform-verifier-android v0.2.0`
  - `schannel v0.1.30`
  - `security-framework v3.7.0`
  - `security-framework-sys v2.17.0`
  - `webpki-root-certs v1.0.12`

`cargo tree -p rustls-platform-verifier` on Windows (`x86_64-pc-windows-msvc`):
```text
rustls-platform-verifier v0.7.1
├── log v0.4.35
├── rustls v0.23.46
└── windows-sys v0.52.0
    └── windows-targets v0.52.6
        └── windows_x86_64_msvc v0.52.6
```

### 5. `git diff --stat` and `git status -sb` (before writing this report)

```text
 Cargo.lock                      | 103 ++++++++++++++++++++++++++++++++++++++++
 Cargo.toml                      |   2 +-
 README.md                       |   2 +-
 crates/rtt-llm/src/transport.rs |  44 ++++++++++++++++-
 4 files changed, 148 insertions(+), 3 deletions(-)
```

```text
## rtt/w1-tls
 M Cargo.lock
 M Cargo.toml
 M README.md
 M crates/rtt-llm/src/transport.rs
```

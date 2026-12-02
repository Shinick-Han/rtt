# TLS Platform Verification Plan (`tls`)

Date: 2026-12-02  
Goal: Use Windows OS certificate verification (`rustls-platform-verifier` via `ureq`'s built-in `platform-verifier` feature) for all HTTPS requests in `rtt-llm`, so enterprise CAs and leaf-only servers backed by the Windows certificate store work the same way as browsers, `curl (schannel)`, and `.NET X509Chain`.

---

## 1. Problem & Root Cause

Real-user report on Windows 11 (`rtt 0.11.2`, `provider: custom`, corporate HTTPS gateway over VPN presenting only the leaf certificate):

- Every LLM call fails with `invalid peer certificate: UnknownIssuer`.
- `Cargo.toml` enables `ureq = "3.5.2"` with default features (`rustls`, `gzip` -> `webpki-roots`).
- `crates/rtt-llm/src/transport.rs::build_agent()` (shared by all HTTPS callers: `client.rs` and all 3 call sites in `catalog.rs`) leaves `TlsConfig` at its default `RootCerts::WebPki`.
- `RootCerts::WebPki` checks only bundled public roots and neither reads Windows `ROOT`/`CA` stores nor resolves missing intermediate certificates via Windows CryptoAPI / AIA.

---

## 2. Chosen Approach (`search-first`)

Enable `ureq`'s built-in `platform-verifier` feature (`rustls-platform-verifier 0.7.1`, MIT OR Apache-2.0) and set `RootCerts::PlatformVerifier` in `build_agent()`.

Verified from primary sources (`ureq-3.5.2/src/tls/rustls.rs:186-192` and `rustls-platform-verifier-0.7.1/src/verification/windows.rs:464-493, 615-675`):
- Delegates chain building to Windows `CertGetCertificateChain` with `HCCE_CURRENT_USER` (Local Machine + Current User `ROOT`, `CA`, `AuthRoot` stores) and AIA retrieval (`dwUrlRetrievalTimeout = 10s`), completing missing intermediates for leaf-only servers.
- Calls `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL)` with `CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS`, so unreachable CRL/OCSP endpoints behind corporate VPNs/firewalls do not cause false failures.
- Reuses `windows-sys 0.61.2`, `rustls 0.23`, and `log 0.4` already in `Cargo.lock`; adds only `rustls-platform-verifier` (no C dependencies, compatible with `+crt-static` and `scripts/check-imports.ps1`).
- Keeps `RustlsConnector` and `CancellableConnector` unchanged.

---

## 3. Sizing (`anti-defensive-build`)

`Core: enable ureq platform-verifier feature and configure RootCerts::PlatformVerifier in build_agent(), about 8 lines.`

Stop line: 24 lines of production code (excluding tests and `Cargo.lock`).

---

## 4. Scope & Ownership (Single Worker: W1)

Branch: `rtt/w1-tls` in `.worktrees/w1`.

| Item | Path | Change |
|---|---|---|
| `TLS-1` | `Cargo.toml`, `Cargo.lock` | Change `ureq = "3.5.2"` to `ureq = { version = "3.5.2", features = ["platform-verifier"] }` under `[workspace.dependencies]`. |
| `TLS-2` | `crates/rtt-llm/src/transport.rs` | Configure `TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build()` on `Agent::config_builder()` in `build_agent()`. Keep `.http_status_as_error(false)`, `.max_redirects(0)`, `.proxy(None)`, `.timeout_connect(...)`, and `CancellableConnector` + `RustlsConnector` intact. |
| `TLS-3` | `crates/rtt-llm/src/transport.rs` | Add offline unit tests confirming `build_agent()` sets `RootCerts::PlatformVerifier` with `TlsProvider::Rustls`, SNI on, and verification enabled, and that initiating an HTTPS connection through `build_agent()` to a loopback listener initializes the platform verifier inside `RustlsConnector` without panicking. |
| `TLS-4` | `README.md` | Add one English sentence under `## Supported providers` stating that HTTPS certificate verification uses the Windows certificate store (including enterprise root and intermediate CAs). |

---

## 5. Added Guards

None. TLS verification remains strictly enabled (full hostname, chain, and Windows policy checks).

---

## 6. Left Out, and the Result

- **Custom CA bundle (`ca_file` in `config.json` / `SSL_CERT_FILE`)**: left out. Windows users (even without admin rights) can install enterprise CAs into the Current User certificate store, and `RootCerts::Specific` in pure `rustls` would still fail on leaf-only servers unless intermediates are manually bundled. If a user later needs file-based CAs outside the Windows store, it can be added cleanly as a separate change.
- **Skip TLS verification toggle (`disable_verification`)**: left out. Disabling certificate verification weakens security unnecessarily when OS verification solves the reported issue properly.
- **`native-tls` (Schannel) swap**: left out. Replacing `RustlsConnector` adds more dependencies and changes cancellation/error behavior without adding certificate verification capability beyond `rustls-platform-verifier`.
- **Proxy configuration changes (`.proxy(None)`)**: left out (`C-SEC-3`); the reported environment reaches the gateway directly over VPN.

---

## 7. Acceptance Criteria & Verification

1. `scripts/check.ps1` passes (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `sync-version --check`, `check-hangul`, `check-deps`).
2. `cargo build --release -p rtt-tui` succeeds and `scripts/check-imports.ps1 target/release/rtt.exe` passes (no dynamic VC++ CRT DLL imports).
3. New `rtt-llm` unit tests verify `RootCerts::PlatformVerifier` configuration and runtime initialization inside `RustlsConnector`.
4. After merge to `main`, orchestrator verifies public HTTPS connectivity with the existing `#[ignore]` public-price test (`pt_live_fetch_public_prices_contains_gpt_4o_mini`, no API key required) and runs `scripts/npm-smoke.ps1` before release. Real corporate leaf-only gateway validation remains for the reporter on their PC.

Completed W3-m4-wire-ui. Implementation commit `25b45f4` on `feat/m4-wire-ui`, based on `a6c1d70`.

Core: estimated 190, actual 222. Added: code 269 lines, tests 287 lines.

The implementation diff adds 269 and removes 38 production lines under `crates/`. The core count is the resulting 231 net lines less nine struct-literal field additions (gate, prepared assembly, Settings defaults, status bar, launch and loop parameters). Test files and inline test modules add 287 and remove 17 lines. README, generated captures and the approved one-line lockfile edge are counted separately.

## Delivered

- The caption factory subscribes to fresh audio on each streaming gate opening. OpenAI reuses the resolved OpenAI translation credential, with a saved OpenAI key or environment fallback after onboarding. Soniox uses `SONIOX_API_KEY`. Both receive the configured model and up to 50 glossary terms. See `crates/rtt-runtime/src/assembly.rs:122` and `crates/rtt-tui/src/runner.rs:1125`.
- `--stt` selects the caption engine for one run. Settings saves the next launch's preference and marks it when the running engine differs. F10, the status bar and Settings show `Auto` during streaming. The translation target remains editable. See `crates/rtt-tui/src/runner.rs:1217`, `crates/rtt-tui/tests/m4_stt_ui_tests.rs:62` and `README.md:66`.

## Added guards

| User action or condition | Result | Evidence |
|---|---|---|
| Start streaming with the mic off, then enable mic transcription | The gate starts system-only capture first and switches to full metering for the mic. | `crates/rtt-runtime/src/gate.rs:789` |
| Start a streaming engine without its credential or audio subscription | The caption source emits an unavailable status with the reason. | `crates/rtt-runtime/src/assembly.rs:715` |
| Start streaming on a PC without Windows Live Captions consent, or reopen the caption gate | Startup skips the Windows consent probe. Each gate opening uses the selected streaming engine. | `crates/rtt-tui/src/runner.rs:1082`, `crates/rtt-tui/src/runner.rs:1368` |
| Use `--from`, F10 or Settings during streaming | Caption recognition stays automatic. The runtime also ignores registry locale requests when the gate is closed. | `crates/rtt-tui/src/runner.rs:1259`, `crates/rtt-runtime/src/gate.rs:279` and `:558` |
| Cycle the engine when config writes fail | Settings restores the previous preference and displays the write error. | `crates/rtt-tui/src/runner.rs:946` |

## Validation

- `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` printed `ALL CHECKS PASSED`. It ran rustfmt, Clippy with warnings denied, workspace tests, version sync, the Hangul check (191 files), and the TUI dependency boundary check. Settings captures were regenerated with `RTT_UPDATE_CAPTURES=1` and compared again in the ordinary workspace run.
- `cargo build --release -p rtt-tui` exited 0 with the worktree's `.cargo/config.toml` setting `+crt-static`. `target/release/rtt.exe --help` listed all three backends.
- `Get-Item target/release/rtt.exe` measured **13,097,984 bytes**, **435,200 bytes larger** than the supplied 12,662,784-byte v0.14.0 baseline. Build output is under `C:\Users\user\source\RTT\.worktrees\w4\target`.
- `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check-imports.ps1 target/release/rtt.exe` exited 0. Its complete import list follows.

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
kernel32.dll
mmdevapi.dll
ntdll.dll
ole32.dll
oleaut32.dll
propsys.dll
user32.dll
WS2_32.dll
```

## Left out

- Changing engines during a running session, entering Soniox credentials in Settings, and editing model names in the TUI were outside the assignment.
- Live transcription accuracy and real-device audio capture were not tested. The engine-selection, input and persistence checks used headless tests and synthetic credentials.

## Objections

A WASAPI device-open failure and an absent audio subscription are different conditions. The gate logs the former (`crates/rtt-runtime/src/gate.rs:409`). The Windows meter can still allocate a receiver (`crates/rtt-audio/src/meter.rs:306`), so the missing-subscription banner (`crates/rtt-runtime/src/assembly.rs:142`) does not diagnose every silent device. No open scope questions remain. The integration owner approved the generated `Cargo.lock` edge for this branch.

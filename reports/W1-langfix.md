# W1 Report — langfix (Backend, Captions, Window/Popup Hiding)

Done: implemented `LF-C1..LF-C3`, `LF-H1..LF-H2`, `LF-M1`, and tests `LF-T1..LF-T6` on branch `rtt/w1-langfix`, and `scripts\check.ps1` passed across the workspace.

Core: estimated 135, actual 185 (net across `locale_reg.rs`, `controller.rs`, `uia.rs`, `mic_menu.rs`, `source.rs`, `engine.rs`, `config.rs`). Added: code 254 net lines (+497 / -243 across non-test source and `crates/rtt-captions/Cargo.toml`), tests 1070 net lines (+1084 / -14).

## Implemented Scope

- **Contract (`crates/rtt-session-core/src/lib.rs`)**:
  - Bumped `SESSION_CONTRACT_VERSION` from `6` to `7`.
  - Added `CaptionLocaleSwitch::take_desired(&self) -> Option<CaptionLocale>`.
  - Added `SessionCommand::SetTranslateMe(bool)` and `SessionUpdate::TranslateMe(bool)` without changing `LanguageStatus` fields.
  - Added default-implemented `EngineGate::set_translate_me(&self, _on: bool)` and `EngineGate::translate_me(&self) -> bool` (0 edits to existing mock `EngineGate` implementations).
- **Locale parsing & switching (`crates/rtt-captions`)**:
  - **LF-C1 (`locale_reg.rs`)**: Parsed `.Translation.1_` speech packages (case-insensitive) while continuing to ignore `.2_`; stripped trailing `.Translation` and mapped `zh-Hans-CN`/`zh-Hant-HK`/`zh-Hant-TW` in `current_caption_locale_with()`.
  - **LF-C2 (`controller.rs`, `source.rs`)**: Added `LiveCaptionsController::close_for_restart()` (`shutdown()` when `launched_by_us`, else `WM_CLOSE` + 3s poll at 50ms) and `CaptionBackend::close_for_locale_switch()`. `LocaleSwitchSync::on_poll()` consumes `take_desired()`, closes before writing registry, restarts when closed, or writes registry and sets `NeedsRestart` when external Live Captions stays open. Normal `Drop`/`shutdown()` keeps `restore_if_hidden()` only for external instances.
  - **LF-C3 (`source.rs`)**: Raised `LOCALE_SWITCH_TIMEOUT` to 20s; removed `handled_desired`; `on_connected()` recovers from `Failed` to `Set(loc)` when registry matches `failed_to`, and preserves `Failed` when mismatched; new requests clear `failed_to` and retry immediately.
- **Window & mic popup hiding (`crates/rtt-captions`)**:
  - **LF-H1 (`Cargo.toml`, `controller.rs`, `uia.rs`, `source.rs`)**: Added `"Win32_Graphics_Dwm"` to `windows` features (`Cargo.lock` unchanged). Reduced `attach_or_launch()` poll to 10ms. `Win32Backend::connect()` calls `controller.stealth_hide()` before `wait_for_first_read_inner()` (DWM transition disable + `WS_EX_TOOLWINDOW | WS_EX_LAYERED` + `alpha = 0`), re-applying stealth to any recreated startup HWND. `fix_and_hide()` resizes only `< 100px` in place without relocating off-screen coordinates to `(800, 600)` and minimizes in place via `SetWindowPlacement(WPF_SETMINPOSITION, (-32000, -32000), SW_SHOWMINNOACTIVE)`. `restore_if_hidden()` restores `alpha = 255` -> `original_ex_style` -> `DWMWA_TRANSITIONS_FORCEDISABLED = 0` -> `SW_RESTORE` if needed.
  - **LF-H2 (`mic_menu.rs`, `controller.rs`, `source.rs`)**: Combined read+toggle into single-pass `set_include_microphone_returning_prev()` used by `MicOptionSync::apply_enable()`. Removed post-toggle menu reopen when flyout auto-closes. Reduced `POLL_SLICE` to 10ms and applied stealth styling immediately to every same-PID popup HWND (`phwnd != self.hwnd`). Preserved public signatures of `wait_for_first_read`, `include_microphone`, and `set_include_microphone`.
- **Live `speaker.translate_me` (`rtt-pipeline`, `rtt-runtime`, `rtt-session`)**:
  - **LF-M1**: Added `PipelineDeps::translate_me` + `with_translate_me()` and live atomic check in `PipelineEngine::should_skip_translation_for_speaker()` (leaving `SpeakerAttribution` unchanged). Wired `SharedEngineGate::translate_me_flag` through `AssembledRuntime::start_gated_inner()` and `prepare_session_with_overrides()`. Added `update_tui_speaker_translate_me()` sharing a `read_tui_json_object()` helper, plus `SessionControllerConfig::translate_me`, `snapshot()` inclusion, and `SetTranslateMe` handling.
  - Added only the 2 compile-only match arms in `crates/rtt-tui/src/state/mod.rs` and `crates/rtt-tui/src/fake_backend.rs`.

## Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `close_for_restart()` returning `false` -> `NeedsRestart` fallback (`LF-C2`) | Requests a caption locale switch while an external `LiveCaptions.exe` does not exit within 3s of `WM_CLOSE` | `NeedsRestart { to }` status; caption reading continues until Live Captions is restarted |
| `restore_if_hidden()` restoring `alpha = 255` before `original_ex_style` and DWM transitions (`LF-H1`) | Runs RTT with a pre-existing `LiveCaptions.exe` hidden and then exits RTT | External Live Captions reappears opaque instead of remaining invisible |
| `read_tui_json_object()` refusing to overwrite corrupt/non-object `tui.json` (`LF-M1`, shared with existing writers) | Toggles `speaker.translate_me` while `tui.json` contains a syntax error | Live toggle still works for the session; broken `tui.json` is left untouched |

## Left Out, and the Result

- `CaptionLocaleSwitch` `u64` sequence counter: omitted because `take_desired()` already consumes each local re-runnable request cleanly; same-locale retry works immediately.
- `SetWinEventHook` / Win32 message pump for popups: omitted in favor of `POLL_SLICE = 10ms` + immediate stealth styling on `find_same_pid_popups()`; a brief popup frame before the 10ms poll remains possible on real hardware.
- Output script/character heuristic detector and Copilot+ UIA translation menu clicking: omitted; no false warnings on mixed-language captions and no unverified UIA clicks.
- Re-translating already-completed `Speaker::Me` lines on toggle: omitted; toggling `speaker.translate_me` applies immediately to subsequent lines only.
- New file locks/backup/migration for `tui.json`: omitted; reused existing `write_tui_json_value()`.

## For the Owner & Objections

- **Objections**: None on cut guards.
- **Note on `mic_sync.on_disconnected()` ordering (`crates/rtt-captions/src/source.rs:514-519`)**: `mic_sync.on_disconnected()` is invoked right after `close_for_locale_switch()` returns `true` rather than before it. Calling it before a failed close (`NeedsRestart`) would clear `applied_on` and leave `mic_switch` stuck in `Pending` with no reconnect to restore `On`.
- **Observation (`probes/lc-lang/src/win32.rs:158`)**: Running a dry `cargo check` on the standalone probe `probes/lc-lang` confirmed all three preserved signatures (`wait_for_first_read`, `include_microphone`, `set_include_microphone`) compile, while `probes/lc-lang/src/win32.rs:158` has a pre-existing error calling removed `UiaCaptionReader::read_ready_guidance`. Left untouched as out of scope.

## Updated Existing Tests & New Tests

- **Updated existing tests (behavior changed by plan)**:
  - `crates/rtt-session-core/src/lib.rs`: `defaults_match_contract`, `nt1_session_notes_settings_contract_roundtrip` (`SESSION_CONTRACT_VERSION == 7`).
  - `crates/rtt-captions/src/source.rs`: `c_t4_user_launched_switch_writes_registry_and_sets_needs_restart_without_closing` (explicitly tests `close_for_locale_switch() == false` fallback to `NeedsRestart` under `LF-C2`).
  - `crates/rtt-pipeline/tests/*.rs` (16 test files): added `translate_me: None` to existing `PipelineDeps` struct literals for the new `pub` field.
- **Added tests (`LF-T1..LF-T6`)**:
  - `LF-T1`: `rtt_captions::locale_reg::tests::lf_t1_parses_copilot_translation_packages_and_chinese_script_aliases`
  - `LF-T2`: `rtt_captions::source::tests::lf_t2_user_launched_switch_restarts_on_close_and_falls_back_to_needs_restart_on_failure`
  - `LF-T3`: `rtt_captions::source::tests::lf_t3_late_reconnect_recovers_failed_when_registry_matches_and_preserves_when_mismatched`
  - `LF-T4`: `rtt_captions::source::tests::lf_t4_retrying_same_locale_after_failed_or_needs_restart_succeeds`, `rtt_session_core::tests::caption_locale_switch_roundtrip` (`take_desired` assertions)
  - `LF-T5`: `rtt_captions::source::tests::lf_t5_mic_option_sync_first_enable_uses_single_pass_and_records_original`, `rtt_captions::mic_menu::tests::lf_t5_auto_close_on_toggle_does_not_reopen_and_returns_prev`
  - `LF-T6`: `rtt_session` (`tests/lang_tests.rs::lf_t6_set_translate_me_updates_gate_persists_speaker_key_and_includes_snapshot`), `rtt_pipeline` (`tests/speaker_attribution_tests.rs::lf_t6_live_translate_me_flag_toggles_me_translation_immediately`), `rtt_runtime` (`tests/speaker_gate_tests.rs::lf_t6_shared_engine_gate_and_runtime_wire_live_translate_me`, `src/app.rs::tests::lf_t6_prepare_session_initializes_translate_me_from_tui_json`)

## Verification (`scripts\check.ps1`)

Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` (exit 0)

- `cargo fmt --check`: passed
- `cargo clippy --workspace --all-targets -- -D warnings`: passed (0 warnings)
- `cargo test --workspace`: passed (`1051 passed; 0 failed; 17 ignored`)
- `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.1`
- `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 173 files`
- `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- `Cargo.lock`: 0 changes

## Unverified Items

- Real-machine `LiveCaptions.exe` launch/restart, DWM/layered transparency (`alpha = 0` / restore `alpha = 255`), WinUI popup stealth hiding, and live Windows registry I/O: **unverified** (excluded from W1 scope by safety rule 4.2; scheduled for orchestrator real-machine pass after merge).

## Build Output Path

- `C:\Users\user\source\RTT\.worktrees\w1\target`

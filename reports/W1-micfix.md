[W1] micfix is done on `rtt/w1-micfix`: `open_mic_item` now reaches the mic item on both the 26H2 and the older Live Captions menus. Code commit `93fd28f`, base `58b5d0c`.

Core: estimated 42, actual 49. Added: code 53 lines, tests 276 lines.
Code is 49 non-test lines in `mic_menu.rs` plus 4 doc comment lines in `controller.rs`, counted from `git diff -U0 58b5d0c`. The stop line was 105.

## Delivered

- `MF-1` (`crates/rtt-captions/src/mic_menu.rs:301-375`): `open_mic_item` expands `AudioSourceMenuFlyoutSubItem` when it is present, otherwise `PreferencesButton` / `PreferencesMenuFlyoutSubItem`. The mic item also matches `LegacyMicrophoneMenuFlyoutItem`. Errors name the submenu that was expanded.
- `MF-2` (`mod tests`): the fake menu has `Win25H2`, `Win26H2` and `Legacy` layouts and shows the mic item only under the submenu that holds it. `toggle` acts on the node the locator points at. Four `mf_t*` tests were added. No existing assertion changed.
- `MF-3` (`crates/rtt-captions/src/controller.rs:284`): doc comment only.

`close_menus`, `reveal`, `rehide`, `snapshot`, `Win32MenuBackend::wait_until`, `set_revealed` and the caption privacy guard in `walk_element` are unchanged.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Korean and English names for `AudioSource` | Presses `F9` on a build where the submenu has no matching `AutomationId` | Mic turns on in Korean or English Windows |
| `Preferences` path (`PreferencesButton` / `PreferencesMenuFlyoutSubItem`) | Presses `F9` on 25H2, or where the new menu is off | Mic turns on |
| `LegacyMicrophoneMenuFlyoutItem` id | Presses `F9` with the new DLLs and the old menu, in a language other than Korean or English | Mic turns on |
| `SUBMENU_PREFS_SETTLE` (80 ms) | Presses `F9` on 26H2 while the flyout is still filling in and shows `Preferences` first | Mic turns on through `AudioSource`. Older menus wait about 80 ms longer |

## Left out, and the result

- Expanding `Preferences` after `AudioSource` fails: the user gets one error naming `AudioSourceMenuFlyoutSubItem`, and the existing retry runs.
- Writing `AudioCaptureMode`, Windows version branches, longer timeouts, more retries: the menu content alone decides the path.
- Labels in other languages: those systems depend on the `AutomationId`.

## For the owner

- No objections to the brief.
- Not run against live Live Captions. The `AudioSourceMenuFlyoutSubItem` runtime id (`mic_menu.rs:145-149`) and `Toggle()` on the transparent second-level popup (`mic_menu.rs:781`) come from the plan's resource analysis and need plan section 7, steps 1 to 3.
- The fake `wait_until` returns after one snapshot when nothing is scripted, so the tests cover waiting for `AudioSource` but not the 80 ms expiry on a menu that only has `Preferences` (`mic_menu.rs:331-341`). Plan section 7 has no 25H2 step.
- Existing defect candidate from plan section 8.3, not changed: `snapshot` makes popups transparent (`mic_menu.rs:781`) and `restore_if_hidden` restores only the main window (`controller.rs:238-280`).

## Verification

Run in `.worktrees/w1` with `CARGO_TARGET_DIR=C:\Users\user\source\RTT\target`.

| Command | Result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo clippy -p rtt-captions --all-targets -- -D warnings` | Passed, no warnings |
| `cargo test -p rtt-captions --lib` | `test result: ok. 49 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` |
| `node scripts/check-hangul.mjs` | `[check-hangul] no Hangul in 191 files` |

### Before the fix

The new tests ran first against the unchanged `open_mic_item` (`cargo test -p rtt-captions --lib -- mic_menu`): 6 passed, 4 failed. The six existing `mic_menu` tests passed and all four `mf_t*` tests failed.

```text
---- mic_menu::tests::mf_t1_26h2_audio_source_submenu_reads_and_sets_mic stdout ----

thread 'mic_menu::tests::mf_t1_26h2_audio_source_submenu_reads_and_sets_mic' (36676) panicked at crates\rtt-captions\src\mic_menu.rs:1631:14:
read off: Win32("MicrophoneMenuFlyoutItem not found after expanding PreferencesButton")

test result: FAILED. 6 passed; 4 failed; 0 ignored; 0 measured; 39 filtered out; finished in 0.00s
```

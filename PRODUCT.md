# Product

<!-- impeccable:product-schema 1 -->

## Platform

native-desktop (Windows 11, 150% DPI; Rust + Slint 1.19.1 software renderer)

> Note: Impeccable's schema lists `web | ios | android | adaptive`. This product is a native Windows desktop app (`rtt.exe`); `impeccable detect` (HTML/CSS) and browser-only flows (`live`) do not apply and are skipped transparently.

## Users

- Single-user personal desktop tool.
- Watches English Discord voice/video streams (developers and streamers chatting, technical discussions) wearing a headset, with RTT pinned always-on-top beside the Discord window at 150% DPI.
- Primary jobs during a stream:
  1. Glance sideways to follow real-time Korean translations of incoming English speech.
  2. At a moment to jump into the conversation, press `Ctrl+Alt+R` (or click the button) to receive 3 English+Korean reply candidates for the latest utterance and speak one aloud in English.

## Product Purpose

Replace the previous heavy multi-process setup (LiveCaptions Translator .NET + Python `rtt_helper.py`, ~620 MB total) with a single lightweight Rust executable (`rtt.exe`) that reads Windows Live Captions, streams sentence-level Korean translations via OpenAI API, and generates 3 spoken-English reply candidates on demand.

Success means:
- Glanceable in under a second without pulling attention away from the Discord stream.
- Spoken reply candidates are immediately readable aloud without hunting through visual noise.
- Lightweight runtime footprint: Working Set ≤ 60 MB (target ~40 MB), average CPU ≤ 3% of 1 core (≤ 0.5% minimized).

## Positioning

A zero-Electron, single-binary Windows always-on-top live interpreter and spoken-reply cue sidekick built for peripheral vision beside Discord — not a chat client, not a SaaS analytics dashboard, and not a full-screen translator.

## Operating Context

- Always-on-top narrow sidekick window (default ~520×620 logical px; minimum 360×300 logical px) sitting adjacent to Discord on a 150% DPI Windows monitor.
- Hands-off passive reading most of the time; bursts of urgent glance-and-speak interaction when the user presses global hotkey `Ctrl+Alt+R` without stealing focus from Discord.
- Configuration lives in `%LOCALAPPDATA%\RTT\config.json` (no settings UI in scope); history and daily cost persist locally.

## Capabilities and Constraints

- Confirmed UI capabilities (from `docs/implementation-plan.md` §6.5 & §7.3):
  - Upper transcript history (up to 2,000 rows in memory, sticky bottom auto-scroll, `EntryState`: `Open`, `Translating`, `Done`, `Failed`).
  - Lower/secondary reply suggestion surface (`ReplyState`: `Idle`, `Generating`, `Done(Some(ReplySet))`, `Done(None)` raw, `Failed`).
  - Global hotkey (`Ctrl+Alt+R` default) + on-screen trigger button.
  - Caption source connectivity states (`SourceStatus`: `Ready`, `Starting`, `Lost`, `Unavailable`) and one-line `Notice`.
  - Real-time cost & usage telemetry (`session_usd`, `today_usd`, `hourly_usd`, `unpriced_model_seen`, `translate_calls`, `input_tokens`, `output_tokens`, `errors`, `partial_translation_on`).
  - Resizable pane boundary + window geometry persistence (`window.json`).
- Technical constraints:
  - Slint 1.19.1 software renderer (`std`, `backend-winit`, `renderer-software`, `compat-1-18`); no Electron, no WebView, no GPU bloat.
  - Working Set ≤ 60 MB; CPU ≤ 3% of 1 core; minimized CPU ≤ 0.5%.
  - Window title must remain `"RTT"` for `FindWindowW` single-instance activation.
  - No audio playback, no system-wide font installation (any custom font must be bundled cleanly or already installed, with license verified).
- Explicitly unconfirmed (`미확인`) product/brand preferences (per orchestrator brief — never fabricated):
  - Brand guidelines: **미확인**
  - Preferred colors: **미확인**
  - Preferred fonts: **미확인**
  - Reference apps the user admires: **미확인**
  - Exact reason why Round-1 C felt slightly less bad than A/B: **미확인** (user only said: `"다 별로야. 일단은 C가 낫긴한데, impeccable이랑 여러가지 design skill들 사용해서 다시한번 꾸며달라고해봐"`)

## Evidence on Hand

- Current shipped UI (`crates/rtt-ui`): `C:\Users\user\source\evidence\rtt\ui-demo-*.png` and `C:\Users\user\source\evidence\rtt\ui-plan\diag-current-*.png`.
- Rejected Round-1 mockups: `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-*.png`, `mock-b-hud.png`, `mock-c-warm.png` (all 3 rejected by user as `"다 별로야"`).
- Baseline memory benchmarks: `reports/W3-G-UI.md` (35.59 MB), `reports/W3-ui.md` (36.71 MB at 2,000 rows 20Hz).

## Product Principles

1. **Peripheral legibility over dashboard completeness**: The user is watching a stream, not operating a control panel. Spoken Korean translations and English reply lines earn almost all visual contrast; telemetry and chrome must recede until needed.
2. **Reading and speaking are distinct postures**: Following live speech (passive, continuous) and picking a spoken reply (active, urgent, transient) should feel unmistakably distinct in visual hierarchy and spatial structure.
3. **Every pixel earns its Working Set**: Visual refinement comes from proportion, typography, tone, and deliberate structure — never from heavy effects, gratuitous boxes, or template chrome.
4. **Honest states without alarm fatigue**: Live captions connecting/reconnecting, partial translation, and reply streaming must be legible at a glance without plastering SaaS badges and status pills across the window.

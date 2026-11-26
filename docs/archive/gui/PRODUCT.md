# Product — RTT

## Platform

Native Windows 11 desktop application (`rtt.exe`, 150% DPI, Rust + Slint 1.19.1 software renderer).

## Users & Job

- Single-user personal desktop tool pinned always-on-top beside Discord at 150% DPI while watching English voice/video streams on a headset.
- Two core jobs:
  1. Glance sideways to follow real-time Korean translations of incoming English speech.
  2. When jumping into the conversation, press `Ctrl+Alt+R` (or click `"답변 추천"`) to receive 3 spoken-English reply candidates with Korean meanings, then say one aloud (or click a row to copy its English sentence).

## Product Purpose

Replace the previous heavy multi-process setup (`LiveCaptionsTranslator.exe` + `rtt_helper.py`, ~620 MB) with a single lightweight Rust executable (`rtt.exe`) that reads Windows Live Captions, translates sentences into Korean via OpenAI API, and generates 3 English reply candidates on demand.

Success criteria:
- Glanceable in under a second beside Discord without visual clutter.
- Lightweight footprint: Working Set ≤ 60 MB, average CPU ≤ 3% of 1 core (≤ 0.5% minimized), clean shutdown ≤ 3 seconds.

## Operating Context & Implemented UI (R4-B)

- Narrow always-on-top sidekick window: default `440×660` logical px, minimum `360×300` logical px, native Win32 frame (`title: "RTT"` for `FindWindowW` single-instance activation), Win11 DWM titlebar colors matching the canvas with hidden default titlebar icon (taskbar icon preserved).
- Automatically follows Windows app light/dark theme (`Palette.color-scheme`) with no in-app theme toggle.
- Type-led layout ([DESIGN.md](file:///C:/Users/user/source/RTT/.worktrees/w5/DESIGN.md)):
  - Rolling transcript stream (up to 2,000 rows in memory, Korean above English, current utterance emphasized in `21px/700`, 22px top fade, sticky bottom auto-scroll, hover-only scrollbar).
  - Minimal bottom dock: today's cost (`"오늘 $0.05"`) on the left, `"답변 추천"` button on the right; when replies are open, 3 borderless rows appear above a single 1px divider with hover copy (`"복사"` → 1s `"복사됨"`) and `"닫기"` / focused `Esc` dismissal.
  - Errors, connectivity warnings, notices, and unparsed `Done(None)` text appear directly above the bottom bar as plain text without boxes or icons.
- Configuration lives in `%LOCALAPPDATA%\RTT\config.json` (no settings UI); window geometry persists in `window.json`, and history/usage persist locally.

## Technical Constraints

- Slint 1.19.1 software renderer (`std`, `backend-winit`, `renderer-software`, `compat-1-18`); no Electron, no WebView.
- Uses system-installed `"Noto Sans KR"` (never bundled into the binary).
- No audio playback, no global tool/font installation, and never log or store `OPENAI_API_KEY`.

## Design History

- Round 1 (3 mockups A/B/C), Round 2 (`R2-1 Cue Sheet`, `R2-2 Whisper Ribbon`, `R2-3 Live Stage`), and Round 3 (3 Lovable web mockups) were rejected by the user (`"이거 AI티가 너무 많이나서 도저히 쓰기가 어려워."` / `"별로 안이쁜디.. 더 깔끔하고 slop같지 않은 디자인 없나"`).
- Round 4 HTML mockup B (`"B로 가자"`) was approved, prototyped (`probes/ui-mock/r4-b/`), and shipped in `crates/rtt-ui`.
- Reference spec: [docs/reference/ui-r4/ui-mock-r4.html](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/ui-mock-r4.html), [docs/reference/ui-r4/r4-b-type.png](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/r4-b-type.png).

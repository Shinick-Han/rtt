# `rtt-tui`

Terminal executable (`rtt.exe`) for RTT. Combines the workspace engine crates (`rtt-runtime`, `rtt-uicommon`, `rtt-captions`, `rtt-llm`, `rtt-pipeline`, `rtt-store`, `rtt-session`, `rtt-audio`) with a `ratatui` terminal interface.

## Running

### Live app

Run in a terminal (Windows Terminal, PowerShell, cmd, etc.):

```powershell
cargo run -p rtt-tui --release -- --theme auto
```

Supported CLI options:

```text
Usage: rtt [--help] [--version] [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe|room] [--from <tag>] [--to <code>] [play <file>]
```

- `--theme auto|dark|light|plain` (default `auto`):
  - `auto`: queries terminal background luminance once via OSC 11 (up to 200ms) before entering raw mode, selects `dark` or `light`, and falls back to `plain` on no response.
  - `dark` / `light`: uses gray-scale `Color::Rgb` foreground roles without background fill or `DIM`, reserving red for errors and recording indicators.
  - `plain`: uses terminal default colors with `BOLD`/`DIM` and ANSI red for errors.
  - Non-empty `NO_COLOR` always forces `plain`.
- Single-instance lock (`Local\RTT_SingleInstance_Mutex_v1`): if RTT is already running, writes `RTT is already running.` to stderr and exits with code 1 without entering the terminal UI.
- Non-TTY stdout: writes `Standard output is not a terminal. Run rtt in a terminal.` to stderr and exits with code 1.
- Uses `%LOCALAPPDATA%\RTT` (or `RTT_DATA_DIR`) for `config.json`, `tui.json`, `usage.json`, `history\YYYY-MM-DD.jsonl`, and `rtt.log`, Windows Credential Manager (`RTT/api-key`) for stored API keys (with `OPENAI_API_KEY` fallback for OpenAI), and `Documents\RTT` for recorded sessions.

### Offline demo (`tui-demo`)

Exercises the TUI with synthetic captions and no Live Captions, network calls, or data directory writes:

```powershell
cargo run -p rtt-tui --example tui-demo
```

Pass `--exit-after-ms` to exit cleanly after a fixed duration:

```powershell
cargo run -p rtt-tui --release --example tui-demo -- --exit-after-ms 60000
```

## Key bindings

| Key | Action |
|---|---|
| `Tab` | Switch tabs (`Live`, `Sessions`, `Playback`) |
| `F1` | Open or close the `Settings` popup |
| `Enter`, `Space`, `r`, `R` | Request reply suggestions for recent captions (ignored while generating) |
| Global hotkey (`config.hotkey`, default `ctrl+alt+r`) | Same as above; shows `Hotkey registration failed` if registration fails |
| `1`, `2`, `3` | Copy the selected reply to the clipboard and briefly show `Copied` |
| `Ctrl+C` | Copy the selected text in the `Live` translation, notes, or Say list pane (exits only in text-input screens such as first-run setup, API key entry, Say input, and session rename) |
| `Ctrl+V` | Paste clipboard text into the `Live` Say input line |
| `Ctrl+S` | Open the `Live` save panel to export transcript lines to Markdown |
| `Esc` | Clear active text selection, or close the reply panel or active overlay |
| `F2` | Start or stop recording |
| `F3` | Switch mode (`Translate` / `Transcribe` / `Record only`) |
| `F8` | Summarize the current note in the `Live` notes pane |
| `Shift+F8` | Summarize the selected translation lines or timeline range in a popup, or reopen/close the range summary popup |
| `F9` | Switch mic mode (`Mic off` / `Mic record` / `Mic transcribe` / `Mic room`) |
| `F10` | Open the language panel (`Caption language` and `Translate to`) |
| `Ctrl+L` | Clear the `Live` screen |
| `↑`, `↓`, `PgUp`, `PgDn` | Scroll history (pauses auto-follow when scrolling up) |
| `End` | Jump to the latest line and re-enable auto-follow |
| `q`, `Q` | Quit |

Mouse capture is enabled by default for clicks, scroll wheel, border resizing, and pane-local drag selection; hold `Shift` and drag to use native terminal text selection, or set `"mouse": false` in `tui.json`.

## UI notes

- **Renderer**: `ratatui` alternate screen with `Live`, `Sessions`, and `Playback` tabs plus a centered `Settings` popup (`F1`) with dropdown pickers.
- **Visual hierarchy**: role-based gray-scale theme (`primary`, `body`, `muted`, `rule`, `danger`, `recording`, `selected`), horizontal divider (`─`) above replies, and 1-column left/right margins (right column reserved for the scrollbar).
- **Reply generation indicator**: displays a 1-cell Braille spinner (`Suggesting… · q Quit`) in the bottom key-hint row at ~100ms cadence only while generating; no periodic redraw when idle.
- **History scrollbar**: reserves the rightmost column (`wrap_width = width - 2`) to prevent re-wrapping on scroll; displays a vertical thumb (`│`) only when scrolled up with overflowing history.
- **Current sentence renderer**: abstracted behind the `CurrentSentenceRenderer` trait (`BoldCurrentRenderer` default) so rendering of the active sentence can be swapped independently of layout and scrolling.

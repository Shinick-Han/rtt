# RTT

Real-time captions, translation, reply suggestions, live notes, and audio recording/playback for Windows Live Captions in the terminal.

## Requirements

- Windows 11 22H2 or later with Live Captions (without Live Captions, only recording and playback work)
- Node.js 18 or later (used only to install and update; `rtt` runs `rtt.exe` directly)
- A supported LLM API key (optional; transcription, recording, and playback work without a key)

## Getting started

1. Install the package globally:

```powershell
npm i -g @bitefoundry/rtt
```

2. Run `rtt` in a terminal:

```powershell
rtt
```

3. **Live Captions setup**: On a Windows account that has not used Live Captions before, the Live Captions window opens. Accept the prompt to download speech files; setup continues automatically when ready. Press `Esc` to skip and run in record-only mode for that run.
4. **API key**: Paste an API key and press `Enter`. RTT detects the provider from the key prefix (or use `←` / `→` to choose a provider) and loads available chat models. Press `Esc` to start without a key (transcription only).
5. **Select model**: Choose a model for translation and press `Enter` to run a short model test, save the setting, and open the `Live` tab.

Check the installed version or list command-line options:

```powershell
rtt --version
rtt --help
```

## Updating

Close any running `rtt` instance first (Windows locks a running `rtt.exe`), then update:

```powershell
npm update -g @bitefoundry/rtt
```

## Supported providers

All chat calls use the OpenAI-compatible Chat Completions format.

| Provider | Code | Key prefix | API keys page |
|---|---|---|---|
| OpenAI | `openai` | `sk-` | https://platform.openai.com/api-keys |
| Google Gemini | `gemini` | `AIza` | https://aistudio.google.com/apikey |
| Anthropic | `anthropic` | `sk-ant-` | https://platform.claude.com/settings/keys |
| OpenRouter | `openrouter` | `sk-or-` | https://openrouter.ai/keys |
| Groq | `groq` | `gsk_` | https://console.groq.com/keys |
| NVIDIA | `nvidia` | `nvapi-` | https://build.nvidia.com |
| Custom | `custom` | - | Any OpenAI-compatible `https://` base URL |

Model prices and cost estimates are resolved from the OpenRouter model list (OpenRouter), the public OpenRouter price catalog fetched without sending any API key (OpenAI, Gemini, and Anthropic), and `prices` in `config.json` (USD per 1M tokens with `input`, `cached_input`, and `output`; an entry with the same model ID takes precedence over built-in and public prices). Models without a known price display `Cost unknown`. Example: `"prices": { "my-model": { "input": 0.15, "cached_input": 0.075, "output": 0.6 } }`.

## Languages

Press `F10` (or open the `Settings` tab) to change `Caption language` and `Translate to`. The default target language is `Korean`. Additional caption languages appear after you install their speech language pack in Windows Settings.

## Say

The `Say` pane at the bottom of the `Live` tab lets you type what you want to say in your own language (`Translate to`, default `Korean`) and translate it into the conversation language (`Caption language`, defaulting to `English` when unset or matching your language).

Press `i` (or click the `Say` pane) to focus the input line, type a sentence (up to 500 characters), and press `Enter` to translate it into a natural spoken line. While focused in `Say`, all letter and number keys type into the input line (use `←` / `→` / `Home` / `End` to move the cursor, `Backspace` / `Delete` to edit, `Ctrl+U` to clear the line, `↑` / `↓` or the mouse wheel to scroll the list, and `Esc` to return to the translation pane). Global function keys such as `F2` (Record), `F3` (Mode), `F8` (Summary), and `F9` (Mic) remain active. Click any translated line in the `Say` list to copy it to the clipboard. The `Say` list keeps up to 30 recent items in memory for the current run and is not saved to notes or session transcripts (usage and cost are still included in daily stats).

## Notes

While captions run in `Translate` mode with an API key, RTT periodically extracts live key points into the notes pane inside the `Live` tab (every 2 minutes by default once at least 5 new closed sentences arrive, or every 40 new sentences). Clearing the live view (`Ctrl+L`) also summarizes an ending note automatically when it has at least 20 sentences and no summary yet (`notes_auto_summary`). Configure `Live notes`, `Notes model` (defaults to `Same as translation`), and `Export to` under `Settings` -> `Notes`.

In the `Live` tab, the notes pane appears beside the translation stream on wide terminals (100+ inner columns) or stacked below it on narrower windows. Press `n` to show or hide the notes pane (saved as `notes_pane` in `tui.json`), `←` / `→` to switch scroll focus between the translation and notes panes (scroll with `↑` / `↓` / `PgUp` / `PgDn` / `End`, plus `Home` in notes), and `F8` to generate a streaming one-page summary—showing the notes pane for the current run and returning to `Live` from `Sessions` or `Playback`.

Notes are always saved locally as Markdown and JSON state files under `%LOCALAPPDATA%\RTT\notes\` (`<id>.md` and `<id>.json`) and are not automatically deleted.

To incrementally export notes to an Obsidian vault or a Notion parent page, install the corresponding CLI globally and complete its setup before selecting `Export to` in `Settings`:

```powershell
npm i -g @bitefoundry/obsidian
npm i -g @bitefoundry/notion
```

- **Obsidian**: Register your vault in Obsidian so `bitefoundry-obsidian` can list it; RTT exports into the `RTT` folder inside the selected vault by default.
- **Notion**: Sign in with `notion login` (integration token or OAuth) so `notion` can list your parent pages. Selecting a Notion export destination sends and stores your generated notes on Notion's servers.

Changing `Export to` takes effect starting with the next note. Failed exports remain pending and are retried automatically on later note updates and on the next launch (for notes updated within 7 days).

Notes configuration keys in `%LOCALAPPDATA%\RTT\config.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `notes_enabled` | boolean | `true` | Enable automatic live key points in `Translate` mode |
| `notes_model` | string | `""` | Model ID for notes and summaries (`""` uses `translate_model` and `translate_extra`) |
| `notes_extra` | object | `{"reasoning_effort": "none"}` | Extra JSON request fields merged when `notes_model` is non-empty |
| `notes_interval_s` | integer | `120` | Minimum seconds between automatic keynote updates (minimum `30`) |
| `notes_auto_summary` | boolean | `true` | Automatically summarize an ending note on `Ctrl+L` (20+ sentences) |
| `notes_export` | object | `{"target": "off"}` | Export target for new notes (`off`, `obsidian`, or `notion`) |
| `notes_review` | boolean | `true` | Generate meeting briefs after summaries and enable review-before-merge |
| `review_poll_s` | integer | `300` | Seconds between background review checks (`60`–`3600`) |

## Review

When a note summary finishes (`F8` or `Ctrl+L` auto-summary) and `Review` is enabled under `Settings` -> `Notes`, RTT extracts a structured meeting brief (**Decisions**, **Action items**, and **Open questions**) using `Notes model` and saves a local copy to `%LOCALAPPDATA%\RTT\notes\<id>.brief.md`. If the brief has at least one decision or action item and an export destination is configured, RTT proposes it for review rather than writing unreviewed briefs straight to the final location. While `rtt` is running, it checks pending proposals on startup, every `review_poll_s` seconds (default `300`), and on demand via `Settings` -> `Notes` -> `Review` -> `Check now`, displaying `<n> in review` in the `Live` status bar.

- **Obsidian**: Briefs are uploaded to `<folder>/Review/` (default `RTT/Review/`) with YAML frontmatter `rtt-status: pending`. Review and edit the document in Obsidian, then change `rtt-status` to `approved` for RTT to move your edited brief into `<folder>/Decisions/` (default `RTT/Decisions/`), or `rejected` to move it to the vault `.trash/`.
- **Notion**: Create a review database shared with your Notion integration that includes a `Status` property (status or select) with the four values `Pending`, `Approved`, `Rejected`, and `Merged`. When you turn `Review` on with a Notion export target, choose that database from the picker (databases missing any of the four values are shown dimmed). Edit the proposed row in Notion and set `Status` to `Approved` to publish your edited body as a new page under your Notion export parent page and mark the row `Merged`, or set `Status` to `Rejected` to stop tracking it while leaving the row as is.

To process approved or rejected briefs without opening the terminal UI (for example from a script or Windows Task Scheduler), run:

```powershell
rtt --merge-reviews
```

It prints one line per merged, rejected, or failed brief followed by `pending <n>`, exiting `0` when all checks succeed (including when nothing is pending) and `1` if any item fails.

## Key bindings

| Key | Action |
|---|---|
| `Tab` | Switch tabs (`Live`, `Sessions`, `Playback`, `Settings`) |
| `Enter` / `Space` / `r` | Request reply suggestions for recent captions |
| `Ctrl+Alt+R` | Global hotkey for reply suggestions (change via `hotkey` in `config.json`) |
| `1`, `2`, `3` | Copy a suggested reply |
| `Esc` | Close the reply panel or active overlay |
| `F2` | Start or stop recording |
| `F3` | Switch mode (`Translate` / `Transcribe` / `Record only`) |
| `F8` | Summarize the current note in the `Live` notes pane |
| `F9` | Switch mic mode (`Mic off` / `Mic record` / `Mic transcribe`) |
| `F10` | Open the language panel (`Caption language` and `Translate to`) |
| `n` | Show or hide the `Live` notes pane |
| `i` | Focus the `Live` Say pane to type and translate what you want to say |
| `←` / `→` | Switch scroll focus between the `Live` translation and notes panes |
| `Ctrl+L` | Clear the `Live` screen |
| `↑` / `↓` / `PgUp` / `PgDn` / `End` | Scroll the focused pane and return to the latest line (`Home` jumps to the top in notes) |
| `q` / `Ctrl+C` | Quit |

## Keys

You can rebind 10 live and global actions in `%LOCALAPPDATA%\RTT\tui.json` under `"keys"`:

| Action | Description | Default |
|---|---|---|
| `record` | Start or stop recording | `F2` |
| `mode` | Switch operating mode | `F3` |
| `new_session` | Start a new session | `F4` |
| `summary` | Summarize the current note | `F8` |
| `mic` | Switch microphone mode | `F9` |
| `language` | Open the language panel | `F10` |
| `clear` | Clear the `Live` screen | `Ctrl+L` |
| `notes` | Show or hide the `Live` notes pane | `n` |
| `reply` | Request or retry reply suggestions | `Enter` |
| `say` | Focus the `Live` Say pane | `i` |

Supported key names (case-insensitive): `F1`–`F12`, `Shift+F1`–`Shift+F12`, `Ctrl+<letter>`, and a single ASCII letter or digit (`m`, `7`). Rebinding to a letter automatically adds the matching Korean 2-beolsik IME key on the same physical key, and the previous default key (along with its IME alias) is unbound. Entries with an unknown action name, an unsupported key, or a key that collides with another binding in any active context (including two custom entries that collide with each other) are ignored and reported as a startup notice.

Example in `%LOCALAPPDATA%\RTT\tui.json`:

```json
{
  "keys": {
    "summary": "F12",
    "clear": "Ctrl+K",
    "notes": "m"
  }
}
```

Print the active key bindings, their defaults, and any ignored-entry notices without opening the UI:

```powershell
rtt --keys
```

## Mouse

Mouse input is enabled by default (left click, double-click, and scroll wheel). You can click top tabs, bottom key hints, `Live` status-bar controls (mode, mic, and language), `Live` translation/notes/Say panes to focus, reply suggestions (`1`–`3`) or `Say` translations to copy, `F10` language panel rows and values, the `Playback` progress bar to seek, and rows in `Sessions`, the file explorer, `Playback` transcripts, `Settings`, language editors, model/export pickers, and first-run setup (double-click opens, seeks, or selects; clicking an already-selected `Settings` row also opens it; the wheel scrolls the pane or moves the list selection under the pointer). Mouse capture pauses automatically on API key entry screens so right-click paste works natively; elsewhere, hold `Shift` and drag to select text in Windows Terminal, or set `"mouse": false` in `%LOCALAPPDATA%\RTT\tui.json` to disable mouse capture.

## Pane sizes

In the `Live` tab, drag the border between panes (`│` between translation and notes on wide terminals with 100+ inner columns, or the horizontal `─ Notes ─` and `─ Say ─` dividers) with the left mouse button to resize them. The layout updates live while dragging and saves once when you release the button; double-click a border to reset that divider back to its default size. Clicking a border does not change pane focus, and holding `Shift`, `Ctrl`, or `Alt` ignores dragging so terminal text selection still works.

Minimum pane sizes are always enforced (translation 30 columns × 6 rows, notes 24 columns × 4 rows, `Say` 3 inner rows). When the terminal window shrinks, percentages are re-applied and clamped without changing your saved values, hiding the notes pane first and then `Say` if translation would fall below 6 rows. Users with `"mouse": false` cannot drag borders, but any saved `layout` percentages still apply.

Saved sizes live under `"layout"` in `%LOCALAPPDATA%\RTT\tui.json` as integer percentages (`10`–`90`):

| Key | Description | Default |
|---|---|---|
| `notes_width` | Notes pane width in wide side-by-side layout | `40` |
| `notes_height` | Notes pane height in narrow stacked layout | `35` |
| `say_height` | `Say` pane height at the bottom of `Live` | `25` |

Example in `%LOCALAPPDATA%\RTT\tui.json`:

```json
{
  "layout": {
    "notes_width": 40,
    "notes_height": 35,
    "say_height": 25
  }
}
```

Entries that are not integers in `10`–`90` are ignored individually with a startup notice while keeping valid sibling entries and defaults.

## Data locations

- Settings, daily usage, caption history, notes, and logs: `%LOCALAPPDATA%\RTT` (`config.json`, `tui.json`, `usage.json`, `history\`, `notes\`, `rtt.log`)
- Recorded sessions, audio files, and transcripts: `Documents\RTT` (configurable in `tui.json`)
- API key: Windows Credential Manager generic credential `RTT/api-key` (never saved in `config.json` or logs)

## Uninstalling

1. Run `rtt`, open the `Settings` tab, select `Key`, and press `Del` twice to remove the saved key from Windows Credential Manager.
2. Uninstall the global package:

```powershell
npm uninstall -g @bitefoundry/rtt
```

If you want to remove local data as well, delete `%LOCALAPPDATA%\RTT` and `Documents\RTT`.

## License

MIT

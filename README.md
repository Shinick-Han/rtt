# RTT

Real-time captions, translation, reply suggestions, live notes, and audio recording/playback in the Windows terminal.

## Requirements

- Windows 11 22H2 or later with Live Captions for the default caption engine. Streaming captions use the selected provider instead.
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

3. **Live Captions setup**: With the default caption engine, on a Windows account that has not used Live Captions before, the Live Captions window opens. Accept the prompt to download speech files; setup continues automatically when ready. Press `Esc` to skip and run in record-only mode for that run.
4. **API key**: Paste an API key and press `Enter`. RTT detects the provider from the key prefix (or use `←` / `→` to choose a provider) and loads available chat models. Press `Esc` to start without a key (transcription only).
5. **Select model**: Choose a model for translation and press `Enter` to run a short model test, save the setting, and open the `Live` tab.

Check the installed version, list command-line options, or show estimated API usage:

```powershell
rtt --version
rtt --help
rtt usage
```

Use `--stt <backend>` to select `live-captions`, `openai`, or `soniox` for one run. Run `rtt dictate` for standalone global voice typing into any focused terminal or app (see [Dictate](#dictate)).

## Updating

Close any running `rtt` instance first (Windows locks a running `rtt.exe`), then update:

```powershell
npm update -g @bitefoundry/rtt
```

## Supported providers

All chat calls use the OpenAI-compatible Chat Completions format. HTTPS certificate verification uses the Windows certificate store (including enterprise root and intermediate CAs).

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

Press `F10` (or open `Settings` with `F1` / clicking `Settings` in the top border) to change `Caption language` and `Translate to` via dropdowns or `←` / `→`. The default target language is `Korean`. Additional caption languages appear after you install their speech language pack in Windows Settings.

### Streaming STT (multilingual auto-detect)

Windows Live Captions is the default and runs locally for free. For multilingual
meetings, run `rtt --stt openai` or `rtt --stt soniox`. To save a choice for
future launches, open Settings with `F1` and change `Caption engine`.

| Engine | Default model | Credential | RTT estimate per hour of sent audio |
|---|---|---|---|
| OpenAI Realtime | `gpt-4o-mini-transcribe` with `server_vad` | Saved OpenAI key or `OPENAI_API_KEY` | $0.18 |
| Soniox | `stt-rt-v6` | `SONIOX_API_KEY` environment variable | $0.12 |

Both engines receive system audio, plus microphone audio when mic transcription
is on. After three seconds of silence, RTT pauses audio transmission to avoid
idle audio charges. Up to 50 terms from `glossary.json` guide recognition.
`Caption language` shows `Auto`. When RTT recognizes speech in the `Translate to`
language, it shows the original line and skips the translation call.

In `config.json`, `stt_backend` selects the saved engine. Set `stt_model` to
override its model, or leave it empty to use the engine default.

## Dictate

`rtt dictate` runs a lightweight standalone voice-typing app (separate from the `rtt` meeting TUI, so both can run side by side). It captures your microphone on a global Windows hotkey, or a phone's microphone with [`--remote`](#mobile-web-remote---remote), streams audio to Soniox real-time STT (`stt-rt-v6`, reusing your saved Soniox key from `F1 Settings` or `SONIOX_API_KEY`, plus `glossary.json` terms), and injects the finalized text into the focused window via chunked `SendInput(KEYEVENTF_UNICODE)` without touching the Windows clipboard.

```powershell
# Default: toggle with Right Ctrl (rctrl), mixed ko+en raw transcription, manual Enter
rtt dictate

# Push-to-talk: hold Right Ctrl to speak, release to type
rtt dictate --hold

# Custom hotkey chord + one-way English translation + auto-press Enter
rtt dictate --hold --hotkey ctrl+shift+f9 --to en --submit

# Live: type at the cursor while you speak, correcting words as they are finalized
rtt dictate --live

# Edit: review and fix a draft, then send or copy it
rtt dictate --edit

# Remote: speak from a phone or tablet browser, typing live on this PC
rtt dictate --live --remote

# Both: hold Right Ctrl to use the PC microphone, or speak from the phone
rtt dictate --live --hold --remote
```

- **Right Ctrl (`rctrl`)**: works natively across US/103 (`VK_RCONTROL`) and Korean 101-key (`kbd101a`, `VK_HANJA`) layouts via a low-level keyboard hook that suppresses stray `Ctrl`/Hanja side effects; while active, Right `Ctrl` chords are unavailable (use Left `Ctrl+C` to quit). If Windows restricts low-level hooks on elevated or secure-desktop windows, use `--hotkey ctrl+shift+f9` instead.
- **Target safety**: locks the foreground window (`HWND`, PID, and focused control) when recording stops, waits for held modifiers and `rctrl` to release, verifies focus before each chunk, rejects raw line breaks (`CR`/`LF`), and stops immediately on partial delivery without pressing `Enter`.
- **Consecutive utterances**: delivers overlapping utterances in strict FIFO order and exits cleanly on `Ctrl+C`.
- **Estimated cost**: the estimated cost of each completed utterance is added to `usage.json`, and today's total appears on the `[sent ...]` line or in the `--edit` header (see [Usage](#usage)).

### Control TUI

Except with `--edit`, `rtt dictate` stays open as a small control screen. Change settings with one key, without restarting:

| Key | Action |
|---|---|
| `m` | Switch between `Live` (type while you speak) and `Batch` (type after you finish) |
| `h` | Switch between `Hold` and `Toggle` for the hotkey |
| `r` | Turn the phone remote on or off |
| `p` | Show or hide the pairing QR code |
| `t` | Choose the translation language, or turn translation off |
| `s` | Switch `Enter` between manual and automatic |
| `q` / `Ctrl+C` | Quit |

- **Saved settings**: changes made with `m`, `h`, `r`, `t`, and `s` are saved to `%LOCALAPPDATA%\RTT\dictate.json` (or the `RTT_DATA_DIR` folder) and used the next time you run `rtt dictate`. Command-line flags override them for one run and are not saved. Flags only turn options on; to turn off a saved option, press its key.
- **Command line only**: `--hotkey` is never saved, and `--edit` does not read or change `dictate.json`.
- **Reserved keys**: `m`, `h`, `r`, `p`, `t`, `s`, and `q` cannot be used alone as `--hotkey`; combinations such as `ctrl+m` can.
- **Use a separate window**: run `rtt dictate` in its own terminal window, not in a tab or split pane of the terminal you dictate into. Tabs and panes share one window (`HWND`), so `rtt` cannot tell them apart and refuses to type into its own window.

### Live typing (`--live`)

`rtt dictate --live` locks the focused window when recording starts and types your words at the cursor as you speak, before they are final. When Soniox revises them, only the changed ending is erased with `Backspace` and retyped. Changing focus stops the utterance and leaves the text typed so far.

- **Punctuation and typing**: dictation leaves automatic endpoint detection off so mid-sentence pauses do not insert premature periods before you finish speaking. ASCII, complete Hangul syllables, kana, and common Han characters are typed right away; at any other character, such as an emoji or accented letter, typing waits until the text is final.
- **`--live --to`**: types only the translation. The original speech appears in the `rtt dictate` console preview.
- **Keep the cursor still**: while speaking, do not move the cursor or switch tabs or split panes inside the same terminal window; `rtt` cannot detect this. In inputs with a length limit, autocomplete, or auto-closing brackets, `Backspace` can delete the wrong number of characters. Use `rtt dictate --hold` or `--edit` there.
- **`--live --hold`**: use `rctrl` or a key without modifiers (such as `pause` or `f13`). Chords like `ctrl+shift+f9` are rejected because their held modifiers would turn typed text into shortcuts.
- **`--live --submit`**: presses `Enter` once the whole utterance is final. If an utterance leaves partial text in a window, automatic `Enter` stays off for that window until you restart `rtt dictate`.
- **Back-to-back utterances**: with `--hold --submit`, the first `Enter` waits until you release the hotkey, and the second utterance is typed after it.

### Draft editor (`--edit`)

`rtt dictate --edit` opens a draft in the terminal. Focus the window you want to write to, dictate with the hotkey, then return to the editor to fix the text and send it. Speech is always added at the end of the draft, so you can correct earlier words while speaking. `--edit` cannot be combined with `--live`; with `--submit`, sending also presses `Enter` in the target.

| Key | Action |
|---|---|
| `F2` / `Ctrl+S` | Send the draft to the last window you dictated from. While recording, stop and finalize the speech first |
| `Ctrl+Y` | Copy the draft to the clipboard |
| `Ctrl+V` | Paste, joining lines with spaces |
| `Ctrl+W` / `Ctrl+U` | Delete the previous word / clear the draft |
| `Ctrl+C` | Quit |

`Enter` never sends. With the default `rctrl` hotkey, use Left `Ctrl` for these shortcuts. If you have not typed in the editor yet, it may ask you to press the send key again while it identifies its own window. A failed send keeps the draft.

The draft is a single line, and tabs or panes in the editor's own terminal window cannot be targets: run `--edit` in a separate window, or copy with `Ctrl+Y`.

### Mobile web remote (`--remote`)

`rtt dictate --live --remote` uses a phone or tablet as the microphone and types into the focused window on your PC. Without `--live`, the text is typed after you finish speaking. The phone needs only a browser on Android, iOS, or iPadOS: no app and no Tailscale account.

1. Install [tailcat](https://github.com/tailscale/tailcat) 0.8.0 or later on the PC, on your `PATH`: `scoop install tailcat`.
2. Run `rtt dictate --live --remote` in a terminal and scan the QR code with the device's camera.
3. Tap `Tap to Enable Microphone` and allow access, then focus the window you want to type into on the PC.

| Button | Action |
|---|---|
| `Hold to Speak` | Record while held; release to finish the utterance |
| `Send` | Press `Enter` once in the window that received the last utterance |
| `Cancel` | Stop the current utterance; text already typed stays |

- **Options**: works with `--live`, `--to`, and `--submit` (which presses `Enter` automatically, so `Send` is not used). It cannot be combined with `--edit`.
- **Phone and PC together**: the PC hotkey keeps working while the remote is on, including with `--hold` and `--hotkey`. Only one microphone records at a time; text from both is typed in the order you spoke.
- **Network and encryption**: audio and control messages between the device and the PC are end-to-end encrypted with WireGuard and pass through Tailscale's public DERP relays, so speed depends on those relays. The PC then sends the audio to Soniox, as in the other dictate modes. Your Soniox key stays on the PC.
- **Keep the QR code private**: each run creates a new address and token. While `rtt dictate --remote` is running, anyone with that QR code or its link can type into your PC. Press `r` to turn the remote off, or `Ctrl+C` to quit.

## Usage

`rtt usage` prints estimated API costs for today, the last 7 days, this month, and all time, followed by the most recent days with usage:

```powershell
rtt usage
```

Daily totals from `rtt` and `rtt dictate` are stored in `%LOCALAPPDATA%\RTT\usage.json`. If `RTT_DATA_DIR` is set, `usage.json` is read from and saved to that folder instead.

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

## Context & Glossary

RTT adds a short session context to live translations (including partial ones), reply suggestions, and `Say`, so names and terms stay consistent and common speech-to-text mishearings resolve to the right word. This uses no extra API calls.

- **Active Context Card**: the last 10 items (key points, pins, and memos) of the current note. Until the current note has an item, the last 6 items of the previous note shown at startup are used instead. Edits and deletions apply to the next request, and `Ctrl+L` clears the items.
- **Topic**: set `context_hint` in `%LOCALAPPDATA%\RTT\config.json` (for example `"context_hint": "Weekly product sync"`), or run `rtt --topic "<text>"` to use a different topic for one run without saving it.
- **Glossary**: list proper nouns and domain terms in `%LOCALAPPDATA%\RTT\glossary.json`. Each item is a term string or an object with `term`, optional `aliases` (known mishearings), and an optional `note`:

```json
[
  "Kubernetes",
  { "term": "Stackbite", "aliases": ["stack byte", "stack bite"], "note": "multi-agent workspace" }
]
```

Glossary changes apply on the next launch. Invalid entries are skipped with a startup notice while the rest still load. Large glossaries are trimmed to a fixed prompt budget (topic first, then glossary entries in file order, then the newest note items).

### Obsidian vault context

RTT can also draw on an Obsidian vault through the `bitefoundry-obsidian` CLI. The vault is only read, and this adds no extra API calls or translation delay.

- **Which vault** (chosen at launch): `rtt --vault <name>` for one run (not saved), else `"context_vault"` in `config.json`, else the vault you export notes to (`Settings -> Notes -> Export to -> Obsidian`). `off` in either place (`rtt --vault off`, `"context_vault": "off"`) turns vault context off. With none of these set, RTT does not read any vault.
- **Vault Auto-Glossary**: at startup, note titles and aliases join the glossary (`glossary.json` entries first, then up to 15 vault terms per request, terms mentioned in the session first). RTT session notes, `Review/` drafts, and `YYYY-MM-DD` daily notes are skipped.
- **Background context**: as the topic, notes, and captions change, RTT searches the vault in the background (FTS5 full-text search on up to 3 terms, at most every 10 seconds) and adds short excerpts from the top matches and one linked note to the prompt.
- If `bitefoundry-obsidian` is not installed or the vault cannot be read, RTT shows one startup notice and continues without vault context.

### Speaker voices

RTT tells the other side's voices apart and puts a speaker header (`Speaker 1`, `Speaker 2`, ...) above each turn in `Live`. It listens to the system audio only, so it also works with `Mic: Off` and never opens the microphone for it.

- **Name, confirm, merge**: press `p` in `Live` to open the `Name speaker` popup on the most recent speaker. `Up`/`Down` picks another speaker, type a name, and `Enter` saves it (`Esc` cancels). A returning voice shows as a tentative match such as `Alice?` with the name already filled in, so `p` then `Enter` confirms it. Typing a name that already exists merges the voice into that profile, which also fixes one person split into two speakers.
- **Profiles stay local**: named voices are saved only in `%LOCALAPPDATA%\RTT\speakers.json` and never leave your PC. Add an optional one-line `note` to a profile (for example `"note": "VP Eng, prefers concise bullets"`) and RTT adds it to the prompt context while that speaker is talking. Edit or delete profiles in that file directly.
- **Turning it off**: `rtt --no-diarize` turns speaker voices off for one run without saving. `F1` Settings -> `Speaker voices` saves On/Off to `config.json` (`speaker_diarization`) for the next launch.
- Two people talking over each other at the same moment are labelled as the dominant speaker.

On first use RTT downloads the speaker model `resnet34_int8.onnx` (6.5 MB) once, checks its SHA-256, and caches it in `%LOCALAPPDATA%\RTT\models\`. Speaker voices are powered by [polyvoice](https://github.com/ekhodzitsky/polyvoice) (MIT) and the WeSpeaker VoxCeleb ResNet34 pretrained weights (**CC-BY-4.0**).

## History

On startup, RTT loads the last 300 saved translation lines above the current run so you can pick up where you left off. Older lines are separated from new lines by a muted `── Earlier ──` divider (or a date divider such as `── Nov 28 ──` when crossing midnight). When you scroll to the top of the `Live` translation pane (`↑`, `PgUp`, or mouse wheel), RTT loads older pages across days within `history_retention_days` until it reaches the beginning (`Start of saved history`). Up to 20,000 lines are kept in memory; when exceeded, the oldest lines are trimmed and loaded again if you scroll back up.

Pressing `Ctrl+L` clears the `Live` screen, including older history, and stops loading older history for the rest of the current run. Relaunching `rtt` loads the last 300 saved lines again. Right after launch, reply suggestions (`Enter`) also draw context from the most recent saved lines until newer captions arrive (cleared by `Ctrl+L`).

When the current run does not yet have any live key points or summary, the `Live` notes pane displays the most recent non-empty note from the last 7 days as read-only (`Previous note · Nov 29 14:36 · F8 continue`). Press `F8` while `Previous note` is shown to reopen that note, summarize it from its saved captions, and continue appending new captions to it; otherwise, as soon as the current note receives its first key point or summary, the pane switches to the new note automatically.

## Saving

Press `Ctrl+S` in the `Live` tab (rebindable via the `save` action) to open the save panel and export translation lines to a Markdown file:

- `Selection (N lines)` — shown at the top and selected by default only when text is selected in the `Live` translation pane
- `Last 10 minutes`
- `Last 30 minutes`
- `Last hour`
- `Since last clear`
- `Today`

Use `↑` / `↓` or click to choose a range, press `Enter` (or click the selected row again) to save, and press `Esc` to close. Saved files are written to `Documents\RTT\Saved\Live YYYY-MM-DD HHMM-HHMM.md` (appending ` (2)`, ` (3)`, and so on if the filename already exists; empty ranges create no file). Each file contains a `# Live YYYY-MM-DD HH:MM–HH:MM` heading followed by timestamped bullets (`- **HH:MM:SS**`), prefixing microphone user lines with `(Me) ` and indenting translations below the source line when present. `Say` lines are not included in saved transcripts.

## Selecting and copying

Drag with the left mouse button inside the `Live` translation pane, notes pane (including a previous note), or `Say` list pane to select text within that pane. Selection starts after moving at least one cell (a plain click keeps normal focus or copy behavior), stays clamped to the pane boundaries, and scrolls automatically when dragging past the top or bottom edge. You can also roll the mouse wheel while holding the left button to scroll the selected pane and extend the selection across off-screen lines.

Press `Ctrl+C` to copy the selected text (rejoining wrapped continuation lines cleanly), clear the selection, and show `Copied` in the status bar. On main tabs (`Live`, `Sessions`, `Playback`) and non-text overlays (including the `Settings` popup overview and dropdowns), `Ctrl+C` is copy-only and does not exit the app — use `q` to quit. In text-input screens where `q` types a letter (first-run setup, API key or base URL entry, `Say` input, and session rename), `Ctrl+C` still exits when nothing is selected. Press `Esc` to clear an active selection before closing overlays.

Press `Ctrl+V` (or use terminal paste) in the `Live` tab to paste clipboard text into the `Say` input line and focus it (newlines are collapsed to spaces, up to 500 characters). Hold `Shift` while dragging to use your terminal's native text selection.

## Timeline and range summary

At the bottom of the `Live` tab (below `Say`, hidden on tiny windows), a single-row timeline bar spans from the earliest loaded caption timestamp to `now` (compressing gaps longer than 10 minutes into a `┊` marker and highlighting the currently visible viewport with `━`). Click a position on the bar to jump the translation pane to that time (click `now` to return to live follow), roll the mouse wheel over the bar to scroll translations, or drag across the bar to pick a time range (`Esc` or clicking the bar clears the picked range).

Press `Shift+F8` (rebindable via `range_summary`, or click `Shift+F8 Summarize` in the bottom hint bar when text is selected in the translation pane) to summarize a specific range in a centered popup without affecting your current live note or exports:

1. Summarizes the current translation selection when lines are selected.
2. Otherwise summarizes the range dragged on the timeline bar.
3. Otherwise reopens the last range summary popup (closing with `Esc`, `Shift+F8`, or clicking outside keeps the result and continues streaming in the background).

Inside the range summary popup, scroll with `↑` / `↓` / `PgUp` / `PgDn` / `Home` / `End`, mouse wheel, or by dragging the scrollbar; press `c` to copy the summary text, `Ctrl+S` once finished to save it to `Documents\RTT\Saved\Summary YYYY-MM-DD HHMM-HHMM.md`, or `Shift+F8` to retry if generation fails.

## Key bindings

| Key | Action |
|---|---|
| `Tab` | Switch tabs (`Live`, `Sessions`, `Playback`) |
| `F1` | Open or close the `Settings` popup (rebindable via `settings`) |
| `Enter` / `Space` / `r` | Request reply suggestions for recent captions |
| `Ctrl+Alt+R` | Global hotkey for reply suggestions (change via `hotkey` in `config.json`) |
| `1`, `2`, `3` | Copy a suggested reply |
| `Ctrl+C` | Copy the selected text in the `Live` translation, notes, or Say list pane (exits only in text-input screens such as first-run setup, API key entry, Say input, and session rename) |
| `Ctrl+V` | Paste clipboard text into the `Live` Say input line |
| `Ctrl+S` | Open the `Live` save panel to export transcript lines to Markdown |
| `Esc` | Clear active text selection, or close the reply panel or active overlay |
| `F2` | Start or stop recording |
| `F3` | Switch mode (`Translate` / `Transcribe` / `Record only`) |
| `F8` | Summarize the current note in the `Live` notes pane |
| `Shift+F8` | Summarize the selected translation lines or timeline range in a popup, or reopen/close the range summary popup (rebindable via `range_summary`) |
| `F9` | Switch mic mode (`Mic off` / `Mic record` / `Mic transcribe`) |
| `F10` | Open the language panel (`Caption language` and `Translate to`) |
| `n` | Show or hide the `Live` notes pane |
| `m` | Open the `Live` inline memo input anchored to the selected lines or latest caption (rebindable via `memo`) |
| `k` | Pin the selected `Live` translation lines as a key point (rebindable via `pin`) |
| `p` | Name or confirm the most recent other-side speaker (see [Speaker voices](#speaker-voices)) |
| `e` / `Del` | Edit a picked memo or pinned key point (`e`), or delete any picked note item (`Del` then `Enter`) |
| `i` | Focus the `Live` Say pane to type and translate what you want to say |
| `←` / `→` | Switch scroll focus between the `Live` translation and notes panes |
| `Ctrl+L` | Clear the `Live` screen |
| `↑` / `↓` / `PgUp` / `PgDn` / `End` | Scroll the focused pane and return to the latest line (`Home` jumps to the top in notes) |
| `q` | Quit |

## Keys

You can rebind 15 live and global actions in `%LOCALAPPDATA%\RTT\tui.json` under `"keys"`:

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
| `save` | Open the `Live` save panel | `Ctrl+S` |
| `settings` | Open or close the `Settings` popup | `F1` |
| `range_summary` | Summarize the selected range or reopen the range summary popup | `Shift+F8` |
| `memo` | Open the `Live` inline memo input | `m` |
| `pin` | Pin selected `Live` translation lines as a key point | `k` |

Supported key names (case-insensitive): `F1`–`F12`, `Shift+F1`–`Shift+F12`, `Ctrl+<letter>`, and a single ASCII letter or digit (`m`, `7`). Rebinding to a letter automatically adds the matching Korean 2-beolsik IME key on the same physical key, and the previous default key (along with its IME alias) is unbound. Entries with an unknown action name, an unsupported key, or a key that collides with another binding in any active context (including two custom entries that collide with each other) are ignored and reported as a startup notice.

Example in `%LOCALAPPDATA%\RTT\tui.json`:

```json
{
  "keys": {
    "summary": "F12",
    "clear": "Ctrl+K",
    "notes": "j"
  }
}
```

Print the active key bindings, their defaults, and any ignored-entry notices without opening the UI:

```powershell
rtt --keys
```

## Mouse

Mouse input is enabled by default (left click, double-click, and scroll wheel). You can click top tabs, the top-right `Settings` button, bottom key hints, `Live` status-bar controls (mode, mic, and language), `Live` translation/notes/Say panes to focus, reply suggestions (`1`–`3`) or `Say` translations to copy, `F10` language panel rows and values, the `Playback` progress bar to seek, and rows in `Sessions`, the file explorer, `Playback` transcripts, the `Settings` popup (clicking outside closes the popup), `Settings` dropdowns (clicking an option confirms it; clicking outside closes only the dropdown), and first-run setup (double-click opens, seeks, or selects; clicking an already-selected `Settings` row also opens its dropdown or key input; the wheel scrolls the pane or moves the list selection under the pointer). You can also press and drag any pane or list scrollbar column up or down to jump and scroll directly. Mouse capture pauses automatically on API key entry screens so right-click paste works natively; elsewhere, hold `Shift` and drag to select text in Windows Terminal, or set `"mouse": false` in `%LOCALAPPDATA%\RTT\tui.json` to disable mouse capture.

## Pane sizes

In the `Live` tab, drag the border between panes (`│` between translation and notes on wide terminals with 100+ inner columns, or the horizontal `─ Notes ─` and `─ Say ─` dividers) with the left mouse button to resize them. When a note has a summary or meeting brief, the notes pane splits into separate scrollable key points and summary sub-panes—stacked with a draggable `Summary` divider line on wide terminals, or side by side with a `│` divider on narrower windows—and dragging or double-clicking that divider resizes or resets it too. The layout updates live while dragging and saves once when you release the button; double-click a border to reset that divider back to its default size. Clicking a border does not change pane focus, and holding `Shift`, `Ctrl`, or `Alt` ignores dragging so terminal text selection still works.

Minimum pane sizes are always enforced (translation 30 columns × 6 rows, notes 24 columns × 4 rows, `Say` 3 inner rows; split notes sub-panes keep at least 4 key-point rows and 3 summary rows on wide terminals, or 24 columns each on narrower windows, falling back to a single list when space is tight). When the terminal window shrinks, percentages are re-applied and clamped without changing your saved values, hiding the notes pane first and then `Say` if translation would fall below 6 rows. Users with `"mouse": false` cannot drag borders, but any saved `layout` percentages still apply.

Saved sizes live under `"layout"` in `%LOCALAPPDATA%\RTT\tui.json` as integer percentages (`10`–`90`):

| Key | Description | Default |
|---|---|---|
| `notes_width` | Notes pane width in wide side-by-side layout | `40` |
| `notes_height` | Notes pane height in narrow stacked layout | `35` |
| `say_height` | `Say` pane height at the bottom of `Live` | `25` |
| `summary_height` | Summary sub-pane height inside Notes in wide layout | `50` |
| `summary_width` | Summary sub-pane width inside Notes in narrow layout | `50` |

Example in `%LOCALAPPDATA%\RTT\tui.json`:

```json
{
  "layout": {
    "notes_width": 40,
    "notes_height": 35,
    "say_height": 25,
    "summary_height": 50,
    "summary_width": 50
  }
}
```

Entries that are not integers in `10`–`90` are ignored individually with a startup notice while keeping valid sibling entries and defaults.

## Data locations

- Settings, daily usage, caption history, notes, speaker profiles, and logs: `%LOCALAPPDATA%\RTT` (`config.json`, `tui.json`, `dictate.json`, `glossary.json`, `speakers.json`, `usage.json`, `history\`, `notes\`, `models\`, `rtt.log`)
- Recorded sessions, audio files, transcripts, and saved `Live` Markdown exports: `Documents\RTT` (`Documents\RTT\Saved` for `Ctrl+S` exports; base folder configurable in `tui.json`)
- API key: Windows Credential Manager generic credential `RTT/api-key` (never saved in `config.json` or logs)

## Uninstalling

1. Run `rtt`, open `Settings` (`F1`), select `Key`, and press `Del` twice to remove the saved key from Windows Credential Manager.
2. Uninstall the global package:

```powershell
npm uninstall -g @bitefoundry/rtt
```

If you want to remove local data as well, delete `%LOCALAPPDATA%\RTT` and `Documents\RTT`.

## License

MIT

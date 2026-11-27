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

## Notes

While captions run in `Translate` mode with an API key, RTT periodically extracts live key points into the `Notes` tab (every 2 minutes by default once at least 5 new closed sentences arrive, or every 40 new sentences). Press `F8` at any time to generate a streaming one-page summary of the current note and open the `Notes` tab. Clearing the live view (`Ctrl+L`) also summarizes an ending note automatically when it has at least 20 sentences and no summary yet (`notes_auto_summary`). Configure `Live notes`, `Notes model` (defaults to `Same as translation`), and `Export to` under `Settings` -> `Notes`.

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

## Key bindings

| Key | Action |
|---|---|
| `Tab` | Switch tabs (`Live`, `Sessions`, `Playback`, `Notes`, `Settings`) |
| `Enter` / `Space` / `r` | Request reply suggestions for recent captions |
| `Ctrl+Alt+R` | Global hotkey for reply suggestions (change via `hotkey` in `config.json`) |
| `1`, `2`, `3` | Copy a suggested reply |
| `Esc` | Close the reply panel or active overlay |
| `F2` | Start or stop recording |
| `F3` | Switch mode (`Translate` / `Transcribe` / `Record only`) |
| `F8` | Summarize the current note and open the `Notes` tab |
| `F9` | Switch mic mode (`Mic off` / `Mic record` / `Mic transcribe`) |
| `F10` | Open the language panel (`Caption language` and `Translate to`) |
| `Ctrl+L` | Clear the `Live` screen |
| `↑` / `↓` / `PgUp` / `PgDn` / `End` | Scroll history and return to the latest line |
| `q` / `Ctrl+C` | Quit |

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

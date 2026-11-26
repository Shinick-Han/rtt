# RTT

Real-time captions, translation, reply suggestions, and audio recording/playback for Windows Live Captions in the terminal.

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
| `F9` | Switch mic mode (`Mic off` / `Mic record` / `Mic transcribe`) |
| `F10` | Open the language panel (`Caption language` and `Translate to`) |
| `Ctrl+L` | Clear the `Live` screen |
| `↑` / `↓` / `PgUp` / `PgDn` / `End` | Scroll history and return to the latest line |
| `q` / `Ctrl+C` | Quit |

## Data locations

- Settings, daily usage, caption history, and logs: `%LOCALAPPDATA%\RTT` (`config.json`, `tui.json`, `usage.json`, `history\`, `rtt.log`)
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

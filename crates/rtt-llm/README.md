# `rtt-llm`

OpenAI Chat Completions client implementing `rtt_core::Translator` and
`rtt_core::ReplySuggester` using blocking HTTP (`ureq` 3.x), keep-alive
connection reuse, cooperative cancellation, and isolated API key handling.

## Public API

```rust
use rtt_core::{Config, ReplySuggester, Translator};
use rtt_llm::{KeySource, OpenAiClient};

// Resolve OPENAI_API_KEY from process env, falling back to HKCU\Environment.
let client = OpenAiClient::new(&Config::default(), KeySource::System);

if !client.has_key() {
    // Pipeline can keep recording captions while disabling LLM calls (P11 / T0.10).
}

// OpenAiClient is cheaply Clone-able (shared keep-alive pool) and implements
// both Translator and ReplySuggester. Or split into boxed trait objects:
let (translator, suggester): (Box<dyn Translator>, Box<dyn ReplySuggester>) =
    client.into_services();
```

### Main exports

- `OpenAiClient`:
  - `OpenAiClient::new(config: &Config, key_source: KeySource) -> Self`
  - `OpenAiClient::with_timeouts(config: &Config, key_source: KeySource, timeouts: ClientTimeouts) -> Self`
  - `OpenAiClient::has_key(&self) -> bool`
  - `OpenAiClient::into_services(self) -> (Box<dyn Translator>, Box<dyn ReplySuggester>)`
  - Implements `Clone`, `Debug` (key redacted), `Translator`, `ReplySuggester`.
- `KeySource`:
  - `KeySource::System` — checks `OPENAI_API_KEY` env var, then `HKCU\Environment` on Windows.
  - `KeySource::Static(ApiKey)` — explicit key (for tests or pre-resolved callers).
  - `KeySource::Missing` — disables calls (`LlmError::MissingKey`).
- `ApiKey`:
  - `ApiKey::new(raw: impl Into<String>) -> Option<Self>` — trims and rejects empty keys; `Debug` always prints `ApiKey([REDACTED])`.
- `ClientTimeouts`:
  - Defaults: `connect = 5s`, `translate = 10s`, `reply = 30s`.
- `parse_reply(raw: &str, glossed: bool) -> Option<ReplySet>`:
  - Strips blank lines, leading `line|reply|option N[:.)-]` labels, and leading `▶`. When `glossed` is `true`, parses target gloss + `(text, gloss)` pairs; when `glossed` is `false`, parses unglossed reply lines with `target_gloss: None` and `gloss: None`.
- `translate_system_prompt(source: Option<Lang>, target: Lang) -> String`, `reply_system_prompt(conversation: Option<Lang>, gloss: Lang) -> String`:
  - Dynamic language-aware system prompt builders (`lang-plan` 4.2 L-1, L-2).
- `TRANSLATE_SYSTEM_PROMPT`, `REPLY_SYSTEM_PROMPT`:
  - Original static en→ko prompts embedded via `include_str!` from `prompts/` (kept for reference).

## Running tests

Offline unit and loopback TCP mock server tests (A2.1~A2.4, U5):

```powershell
cargo test -p rtt-llm
```

Live OpenAI API smoke test (A2.5, 1 translation + 1 streaming reply, < $0.01):

```powershell
$env:RTT_LIVE_TEST = "1"
cargo test -p rtt-llm -- --ignored --nocapture
Remove-Item Env:RTT_LIVE_TEST
```

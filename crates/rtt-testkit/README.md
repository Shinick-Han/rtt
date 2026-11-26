# `rtt-testkit`

Test doubles, deterministic replay fixtures, and time control for RTT workspace crates (`rtt-captions`, `rtt-llm`, `rtt-store`, `rtt-pipeline`, `rtt-tui`).

## Caption Replay JSONL Format

Both `ReplaySource` and W1's expected caption output files (`fixtures/captions/`) use the same newline-delimited JSON format. Each non-empty line is a [`ReplayRecord`]:

```json
{"t_ms": <u64 relative ms>, "event": <rtt_core::CaptionEvent>}
```

### Example JSONL

```jsonl
{"t_ms":0,"event":{"Status":"Starting"}}
{"t_ms":50,"event":{"Status":"Ready"}}
{"t_ms":200,"event":{"Sentence":{"id":1,"text":"Hello everyone","phase":"Open","at":1700000000200}}}
{"t_ms":850,"event":{"Sentence":{"id":1,"text":"Hello everyone.","phase":"Closed","at":1700000000850}}}
{"t_ms":1200,"event":{"Status":{"Lost":{"reason":"window closed"}}}}
{"t_ms":3500,"event":{"Status":"Ready"}}
```

Notes:
- Blank lines are ignored by `parse_jsonl` / `load_jsonl_file`.
- `t_ms` is the relative offset in milliseconds from playback start.
- `event` uses `rtt_core::CaptionEvent`'s standard serde representation:
  - `{"Status": "Starting"}`
  - `{"Status": "Ready"}`
  - `{"Status": {"Lost": {"reason": "..."}}}`
  - `{"Status": {"Unavailable": {"reason": "..."}}}`
  - `{"Sentence": {"id": 1, "text": "...", "phase": "Open" | "Closed", "at": 1700000000000}}`

## Usage Examples

### 1. Replaying captions (`ReplaySource`)

```rust
use std::sync::{Arc, Mutex};
use rtt_core::{CaptionEvent, CaptionSource, StopToken, Timestamp};
use rtt_testkit::{ManualClock, ReplayMode, ReplaySource};

let jsonl = r#"
{"t_ms":0,"event":{"Status":"Ready"}}
{"t_ms":500,"event":{"Sentence":{"id":1,"text":"Well, that was fast.","phase":"Closed","at":1700000000500}}}
"#;

let clock = ManualClock::from_millis(1_700_000_000_000);
let source = Box::new(
    ReplaySource::from_jsonl(jsonl, ReplayMode::Immediate)
        .unwrap()
        .with_manual_clock(clock.clone(), Timestamp::from_millis(1_700_000_000_000)),
);

let events = Arc::new(Mutex::new(Vec::<CaptionEvent>::new()));
let sink_events = Arc::clone(&events);
source.run(
    Box::new(move |ev| sink_events.lock().unwrap().push(ev)),
    StopToken::new(),
);
```

Use `ReplayMode::Realtime` to sleep according to `t_ms` offsets while honoring `StopToken` promptly.

### 2. Injecting delays, errors, and cancellation (`FakeTranslator`, `FakeReplySuggester`)

```rust
use std::time::Duration;
use rtt_core::{CancelToken, LlmError, SentenceId, TranslateRequest, Translator};
use rtt_testkit::{FakeTranslateAction, FakeTranslator};

let translator = FakeTranslator::new();
translator.push_action(
    FakeTranslateAction::err(LlmError::RateLimited { retry_after_ms: Some(500) })
        .with_delay(Duration::from_millis(20)),
);
translator.push_ok("와, 빠르네."); // hangul-ok: B-6 Korean translation sample

let req = TranslateRequest {
    id: SentenceId(1),
    text: "Well, that was fast.".to_string(),
    context: vec![],
};
let cancel = CancelToken::new();

assert!(matches!(translator.translate(&req, &cancel), Err(LlmError::RateLimited { .. })));
let out = translator.translate(&req, &cancel).unwrap();
assert_eq!(out.text, "와, 빠르네."); // hangul-ok: B-6 Korean translation sample
assert_eq!(translator.call_count(), 2);
```

### 3. Recording UI updates (`RecordingUiSink`)

```rust
use rtt_core::{SourceStatus, UiSink, UiUpdate};
use rtt_testkit::RecordingUiSink;

let ui = RecordingUiSink::new();
ui.send(UiUpdate::Source(SourceStatus::Ready));
ui.send(UiUpdate::Notice("Hotkey registration failed".to_string()));

assert_eq!(ui.len(), 2);
assert_eq!(ui.notices(), vec!["Hotkey registration failed"]);
```

### 4. Deterministic time (`ManualClock`)

```rust
use std::time::Duration;
use rtt_core::{Clock, Timestamp};
use rtt_testkit::ManualClock;

let clock = ManualClock::from_millis(1_700_000_000_000);
assert_eq!(clock.now(), Timestamp::from_millis(1_700_000_000_000));
clock.advance(Duration::from_secs(60));
assert_eq!(clock.now(), Timestamp::from_millis(1_700_000_060_000));
```

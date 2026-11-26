# `rtt-pipeline`

Single-threaded state machine coordinating captions, translation scheduling (`P1`-`P11`), reply generation (`R1`-`R5`), cost metering (`T4.5`), and startup history loading (`T4.6`).

Depends only on `rtt-core` traits/types and `rtt-store`. It never depends on `rtt-captions`, `rtt-llm`, or `rtt-tui`.

## Assembly API for `rtt-runtime`

```rust
use std::sync::Arc;
use rtt_core::{StopToken, Translator, ReplySuggester, UiSink};
use rtt_pipeline::{spawn_pipeline, PipelineDeps};
use rtt_store::{load_config, DataStore};

let loaded = load_config(&data_dir);
let store = DataStore::new(&data_dir, "session-id");
let stop = StopToken::new();

let deps = PipelineDeps::production(
    loaded.config,
    store,
    translator,       // Arc<dyn Translator>
    reply_suggester,  // Arc<dyn ReplySuggester>
    ui_sink,          // Arc<dyn UiSink>
    stop.clone(),
)
.with_api_key_state(has_api_key)
.with_startup_notices(loaded.notices);

let handle = spawn_pipeline(deps)?;
let caption_sink = handle.caption_sink();       // pass to CaptionSource::run
let ui_cmd_sink = handle.ui_command_sink();     // pass to UI / hotkey thread

// On shutdown:
handle.stop();
handle.join();
```

## Main Types

- `PipelineDeps`: bundles `Config`, optional `DataStore`, `Arc<dyn Translator>`, `Arc<dyn ReplySuggester>`, `Arc<dyn UiSink>`, `Arc<dyn Clock>`, `UtcOffset`, `StopToken`, `has_api_key`, and `startup_notices`.
- `spawn_pipeline(PipelineDeps) -> std::io::Result<PipelineHandle>`: starts the single-threaded pipeline loop plus 3 dedicated worker threads (`rtt-translate-closed`, `rtt-translate-partial`, `rtt-reply`).
- `PipelineHandle`: non-blocking `caption_sink()`, `ui_command_sink()`, `send_caption()`, `send_command()`, `send_notice()`, `stop()`, and `join()`.
- `PipelineEngine` / `PipelineDriver<S>`: deterministic, single-threaded state machine with injectable `Clock` and `WorkerSpawner` (`InlineSpawner`, `ManualSpawner`, `ThreadSpawner`) so tests run without real sleeps or live API calls.

## Testing

```powershell
cargo test -p rtt-pipeline
```

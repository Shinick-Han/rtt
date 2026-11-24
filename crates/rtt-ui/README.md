# `rtt-ui`

Slint-based Windows GUI crate for RTT (software renderer, Malgun Gothic, dark theme, global hotkey, and window placement persistence).

## Public API for `rtt-app` (W0)

`rtt-ui` exposes a minimal API built exclusively on `rtt-core` UI contracts (`UiUpdate`, `UiCommand`, `UiSink`, `UiCommandSink`, `Config`):

```rust
use std::path::Path;
use std::sync::Arc;
use rtt_core::{Config, UiCommand, UiCommandSink, UiSink};
use rtt_ui::{create_ui, UiOptions};

fn start_gui(config: &Config, data_dir: &Path) -> Result<(), rtt_ui::UiError> {
    let options = UiOptions::from_config(config, Some(data_dir));
    let on_command: UiCommandSink = Box::new(|cmd: UiCommand| {
        // Forward UiCommand::RequestReply / UiCommand::Quit to the pipeline channel (non-blocking).
    });

    // 1. Create the thread-safe UiSink and main-thread UiApp pair.
    let (ui_sink, ui_app) = create_ui(options, on_command);

    // 2. Hand `ui_sink` (implements `UiSink + Clone + Send + Sync`) to background threads.
    let sink: Arc<dyn UiSink> = Arc::new(ui_sink);
    // spawn pipeline with `sink` ...

    // 3. Run the Slint event loop on the main thread (blocks until window close).
    //    On exit: stops the global hotkey thread (<500ms), writes `window.json` once,
    //    and emits `UiCommand::Quit`.
    ui_app.run()
}
```

### Public Types and Functions

- `UiOptions` (`always_on_top`, `hotkey`, `window_state_path`, `enable_hotkey`, `UiOptions::from_config(&Config, Option<&Path>)`)
- `SlintUiSink` (implements `rtt_core::UiSink + Clone + Send + Sync`; non-blocking from any thread; buffers updates sent before `UiApp::run()`)
- `UiApp` (`UiApp::new(options, on_command)`, `UiApp::sink(&self) -> SlintUiSink`, `UiApp::run(self) -> Result<(), UiError>`)
- `create_ui(options, on_command) -> (SlintUiSink, UiApp)`
- `request_quit()` (requests graceful Slint event-loop exit from any thread)
- `UiError` (`thiserror::Error` wrapping `slint::PlatformError`)

## Demo

Run the interactive demo showcasing all `UiUpdate` and `ReplyState`/`SourceStatus`/`EntryState` states with fake data:

```powershell
cargo run -p rtt-ui --example demo
```

Optional CLI flags for scripted verification and screenshots:

- `--scene <cycle|idle|streaming|done|raw|failed|banners|stress>` (default: `cycle`)
- `--exit-after-ms <ms>`
- `--window-state <path>`
- `--hotkey <chord>` (e.g. `ctrl+alt+shift+f11`)
- `--no-hotkey`
- `--log-file <path>`

## Tests

Headless unit tests run without a display or network via `cargo test -p rtt-ui`.
Interactive / GUI verification is exercised through `cargo run --release -p rtt-ui --example demo`.

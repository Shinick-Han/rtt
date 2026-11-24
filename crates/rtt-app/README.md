# `rtt-app`

Single-executable RTT desktop application (`rtt.exe`) assembling `rtt-store`, `rtt-llm`, `rtt-pipeline`, `rtt-ui`, and a `CaptionSource` (`rtt-captions` once merged).

## Runtime Data Directory & `RTT_DATA_DIR`

By default, runtime files (`config.json`, `usage.json`, `window.json`, `history\YYYY-MM-DD.jsonl`, `rtt.log`) are stored in:

```text
%LOCALAPPDATA%\RTT
```

For isolated testing and manual verification without touching the live `%LOCALAPPDATA%\RTT` folder, override the directory with the `RTT_DATA_DIR` environment variable:

```powershell
$env:RTT_DATA_DIR = "$env:TEMP\rtt-manual-test"
# run rtt.exe ...
Remove-Item Env:RTT_DATA_DIR
```

Resolution order (`rtt_app::resolve_data_dir`):
1. `RTT_DATA_DIR` (when set and non-empty)
2. `%LOCALAPPDATA%\RTT`
3. `<OS temp dir>\RTT`

## Key Modules

- `single_instance` (T0.8): Windows named mutex (`Local\RTT_SingleInstance_Mutex_v1`) and existing `"RTT"` window foreground activation. Only module using `unsafe` in `rtt-app`.
- `logging` (T0.9): Rotating file logger writing `<data_dir>\rtt.log` with a single rotation at 5 MiB (`rtt.log.1`).
- `panic_guard` (T0.9): `spawn_guarded` catches worker thread panics via `catch_unwind`, logs them with `log::error!`, and forwards a `UiUpdate::Notice`.
- `startup` (T0.10): `OpenAiClient` key check and missing-key degradation notice.
- `assembly` (T0.7): `AssembledRuntime` and `run_desktop_app` connecting `rtt-store` + `rtt-llm` + `rtt-pipeline` + `rtt-ui` + `Box<dyn CaptionSource>` with deterministic startup/shutdown order.

## Running Tests

All automated tests run offline with isolated temporary directories (using `rtt-testkit` as a dev-dependency only; release `rtt.exe` does not depend on `rtt-testkit`):

```powershell
cargo test -p rtt-app
```

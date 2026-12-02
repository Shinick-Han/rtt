# W2-m3-audio — system-only loopback metering and 30 s 16 kHz PCM ring

Done. `cargo fmt --check`, `cargo clippy -p rtt-audio --all-targets -- -D warnings` and `cargo test -p rtt-audio` pass on `feat/m3-audio`. Code commit `8fa850e`.

Core: estimated 140, actual 166 net production lines (213 added, 47 removed; rustdoc required by `#![warn(missing_docs)]` included). Under the 420 stop line. Tests: 162 lines (99 in `pcm_ring.rs`, 63 in `meter.rs`).

Build output: worktree default `C:\Users\user\source\RTT\.worktrees\w2\target` (601 MB).

## What was built

- `crates/rtt-audio/src/pcm_ring.rs` (new, `pub mod pcm_ring`):
  - `PcmChunk { start, samples: [f32; 320], voiced }`, `PCM_CHUNK_SAMPLES = 320`, `PCM_RING_CAPACITY_CHUNKS = 1_500`, `MIN_VOICED_MS = 800`.
  - `PcmChunk::from_frame(frame, pcm)` (`pcm_ring.rs:40`): `start = frame.at - 20ms`, `voiced = frame.voiced`; silence-padding frames (`pcm = None`) become zero chunks.
  - `downsample_frame` (`pcm_ring.rs:54`): linear interpolation of one 20 ms device frame (960 samples at 48 kHz, 882 at 44.1 kHz, any rate) to 320 samples, `sample / 32768.0`. Sample `i` reads source position `i * len / 320`, so consecutive frames join into one continuous 16 kHz signal.
  - `SystemPcmRing`: `VecDeque` allocated once with 1,500 chunks (about 1.9 MB), oldest evicted.
  - `extract_voiced(from, to, max_ms)` (`pcm_ring.rs:94`): chunks with `start` in `[from, to)` (binary search) → first/last voiced chunk ± 2 chunks, clamped to the window → fewer than 40 voiced chunks (800 ms) returns `Vec::new()` → longer than `max_ms` keeps the centered `max_ms / 20` chunks → concatenated samples.
- `crates/rtt-audio/src/activity.rs`: `SourceMeterCore::ingest_frames` hands each emitted frame its own mono source samples (`None` for gap padding). `ingest_samples` keeps its signature and delegates.
- `crates/rtt-audio/src/meter.rs`:
  - `start_sources(with_mic)` (`meter.rs:142`) is the former `start()` body. The microphone is opened only when `with_mic` is true (`meter.rs:165`).
  - `start()` = `start_sources(true)`, `start_system_only()` = `start_sources(false)` (`meter.rs:290`). Same mode again: `Ok(())`. Other mode: `shutdown` (streams dropped, worker joined) and reopen in the requested mode, so after `start_system_only()` from full mode the microphone stream is released and `is_running(Microphone) == false`.
  - `system_pcm_16k` (`meter.rs:294`) locks `shared.sys_pcm` and calls `extract_voiced`.
  - `process_source_tick` (`meter.rs:429`): for `SystemOutput` only, every analyzed frame (real or padding) is turned into a `PcmChunk` outside the lock and pushed into the ring. Still the single `rtt-audio-meter` thread and the same single loopback stream. The private helpers `TempCollector`, `ingest_into_batch`, `tick_idle_into_batch` were inlined there because the frame callback now also carries PCM.

## Tests added (all deterministic, no device)

- `pcm_ring::m3_downsample_48k_and_44k1_frames_to_continuous_16k_sine`: 5 frames of a 440 Hz sine at 48 kHz and 44.1 kHz → 1,600 samples matching the analytic 16 kHz sine within 2e-3.
- `pcm_ring::m3_ring_keeps_latest_30_seconds`: 1,600 pushes → 1,500 kept, oldest is chunk 100.
- `pcm_ring::m3_extract_trims_unvoiced_edges_to_40ms`: 500 ms silence + 2 s voiced + 500 ms silence → chunks 23..=126 (104 chunks); a window starting inside the voiced span starts exactly at `from`.
- `pcm_ring::m3_extract_under_800ms_voiced_is_empty`: 600 ms voiced → empty; exactly 800 ms → 44 chunks; inverted window → empty.
- `pcm_ring::m3_extract_caps_to_centered_max_ms`: 15 s voiced, `max_ms = 8_000` → 128,000 samples, chunks 175..=574.
- `meter::m3_system_only_loop_buffers_16k_sine_and_keeps_mic_closed`: `run_meter_loop` with `sys_src = Some(48 kHz)`, `mic_src = None`, fake clock; 300 ms silence + 1.2 s 440 Hz + 300 ms silence → `system_pcm_16k` returns 64 chunks: 2 zero chunks, the 16 kHz sine within 1e-3 for all 19,200 samples, 2 zero chunks; `is_running(Microphone)` stays false. Re-run 25 times, 25 passes.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| None beyond the brief's three extraction rules (40 ms edge trim, 800 ms voiced minimum, centered `max_ms` cap) | — | — |

## Left out, and the result

- No stateful `SystemPcmResampler` with its own cursor: each meter frame is already exactly 20 ms of device samples, so it is resampled into exactly one chunk. `start` and `voiced` are the frame's own values, so the ring cannot drift from the activity timeline.
- No anti-alias filter (the brief asks for linear interpolation): system audio above 8 kHz folds into the 16 kHz signal.
- A mode switch (F9 Mic Transcribe on/off while captions run) reopens the loopback too: a few ms of loopback audio are lost and the noise floor restarts. A sentence spanning the toggle may lose that sliver.
- The 1.9 MB ring is allocated when `WasapiActivityMeter` is created, also when diarization is off.
- `stop()` keeps the ring contents, so a sentence closed just before captions stop can still be embedded.
- Not run on real hardware (the brief forbids touching live devices): unverified that the Windows microphone tray icon stays off after `start_system_only()`. The code path: the microphone is opened only at `meter.rs:165`, and `start_system_only()` passes `with_mic = false`.

## Objections / for the owner

- Brief order (800 ms check before the centered cap): a window with voice only at both ends and more than 8 s of silence between them returns the silent center (`crates/rtt-audio/src/pcm_ring.rs:102` vs `:108`). A single caption sentence does not look like that; if it shows up, centering on the voiced chunks instead is a few lines.
- `max_ms` is used in whole chunks (`max_ms / 20`, `pcm_ring.rs:108`); `max_ms = 0` returns an empty `Vec`.
- For W3-m3-wire-ui: calling `start()` or `start_system_only()` repeatedly in the same mode is a no-op; only a mode change reopens streams.
- Kept `PcmChunk` pushes per frame under the ring lock (one 1.3 KB copy per 20 ms) instead of a second batch vector; a batch parameter tripped `clippy::too_many_arguments` on `process_source_tick`.

## Command results

- `cargo fmt --check`: exit 0.
- `cargo clippy -p rtt-audio --all-targets -- -D warnings`: exit 0.
- `cargo test -p rtt-audio`: 42 passed, 0 failed (unit); `tests/device_verify.rs` 0 passed, 5 ignored (pre-existing hardware tests, not run).
- `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 179 files`.

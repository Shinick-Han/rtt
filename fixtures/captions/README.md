# Caption Fixtures (`fixtures/captions/`)

## File Formats

1. **`*.snapshots.jsonl`** — raw Windows Live Captions snapshots produced by `rtt-capture` (T1.7):
   ```json
   {"t_ms": 0, "text": "..."}
   ```
   The first record (`t_ms: 0`) represents the initial text present in `CaptionsTextBlock` at `Ready` (S7 baseline).

2. **`*.expected.jsonl`** — expected [`rtt_testkit::ReplayRecord`] event stream (see `crates/rtt-testkit/README.md`):
   ```json
   {"t_ms": 0, "event": {"Status": "Ready"}}
   {"t_ms": 100, "event": {"Sentence": {"id": 1, "text": "...", "phase": "Open", "at": 1700000000100}}}
   ```
   Expected files use base UTC timestamp `1_700_000_000_000` (`at = 1_700_000_000_000 + t_ms`) and can be loaded directly by `rtt_testkit::ReplaySource::from_jsonl_file`.

## Synthetic Fixtures Included

- `synthetic_01_growth_and_revisions`: character-by-character growth, pause-period revert (`Closed -> Open -> Closed`, S4), closed sentence word revisions (latest and second-to-last id), duplicate snapshot suppression (S2), empty/whitespace gaps, short-line `replace_newlines`.
- `synthetic_02_abbreviations_and_rolling`: startup pre-existing text suppression (S7), abbreviations (`U.S.`, `U.S.A.`, `e.g.`, `Dr.`), decimal numbers (`3.14`), rolling window eviction, and frozen-sentence S3 suppression.
- `synthetic_03_long_400chars_and_edge_cases`: startup idle guidance placeholder (G-UIA S7), punctuation spacing cleanup, >400-char force-close and continuation (S5), and long-line `replace_newlines`.
- `synthetic_04_burst_triggers`: regression fixture preserving the real-broadcast burst re-registration shapes (tail merge with trailing open sentence, low-similarity tail rewrite `"Not not." -> "Not even."`, dropped speculative tail fragments, clipped leading fragment `"It's."`, frozen mid-window split, and genuinely repeated `"Yeah."`).
- `synthetic_05_close_settle`: regression fixture for trailing-sentence 400 ms close settle (continuation during settle without reopen, immediate close when a following sentence starts, close after 400 ms with unchanged snapshots, and immediate 0 ms close for non-trailing sentences).

## Recording Real Captures (User-Coordinated)

When recording public lecture audio fixtures with the user's permission:

```powershell
cargo run -p rtt-captions --example rtt-capture -- --out fixtures/captions/lecture_01.snapshots.jsonl --duration-secs 120
```

To inspect the Live Captions UIA tree without reading caption text (U3 diagnostic):

```powershell
cargo run -p rtt-captions --example rtt-capture -- --dump-tree
```

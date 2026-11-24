# `rtt-store`

Local persistence crate for RTT (implementation plan sections 3.3, 6.6, 6.7, and 7.4 T4.1).

## Responsibilities

- **Configuration (`config.json`)**: `load_config(data_dir)` reads optional fields into `rtt_core::Config`, silently ignores unknown keys, never creates a missing file, and falls back to defaults per invalid field while returning user-facing `notices`.
- **Daily usage (`usage.json`)**: `load_usage(data_dir)` / `save_day_cost(data_dir, day, usd)` / `save_usage_map(data_dir, map)` persist `YYYY-MM-DD -> USD` rounded to 6 decimal places via atomic temporary-file write + rename.
- **Daily caption history (`history/YYYY-MM-DD.jsonl`)**: `append_history`, `load_recent_history(data_dir, limit)`, and `prune_history(data_dir, now, offset, retention_days)` store closed sentences with local RFC 3339 timestamps and a `"session"` field so revisions to the same `(date, session, id)` collapse in place on reload.
- **Synthetic history IDs**: Loaded historical `LogEntry` items are assigned unique `SentenceId` values starting at `HISTORY_ID_BASE` (`1 << 63`) so live session IDs (`1, 2, ...`) never collide with loaded history during `UiUpdate::EntryUpsert`.

## Main API

- `DataStore::new(data_dir, session_id)` / `DataStore::with_offset(data_dir, session_id, utc_offset)`
- `default_data_dir() -> Option<PathBuf>` (`%LOCALAPPDATA%\RTT`)
- `load_config(&Path) -> ConfigLoadResult`
- `load_usage(&Path) -> UsageLoadResult`
- `save_day_cost(&Path, &str, f64) -> Result<(), StoreError>`
- `append_history(&Path, &HistoryRecord, Timestamp, UtcOffset) -> Result<(), StoreError>`
- `load_recent_history(&Path, usize) -> HistoryLoadResult`
- `prune_history(&Path, Timestamp, UtcOffset, u32) -> Result<usize, StoreError>`

## Testing

All tests use isolated OS temporary directories and never touch `%LOCALAPPDATA%\RTT`:

```powershell
cargo test -p rtt-store
```

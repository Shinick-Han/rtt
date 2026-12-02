# W2-m3-pipe — `SpeakerTracker`, `rtt-diarize` lane, `PipelineEngine` wiring

Done. On `feat/m3-pipe`: `cargo fmt --check` exit 0, `cargo clippy -p rtt-pipeline --all-targets -- -D warnings` exit 0, `cargo test -p rtt-pipeline` 178 passed / 0 failed across 23 test binaries (10 new in `tests/diarize_tests.rs`), `node scripts/check-hangul.mjs` → `no Hangul in 179 files`. Only `crates/rtt-pipeline/**` and this report changed. Code commit `38b5861`.

Core: estimated 250, actual 342 (`diarize.rs`). Added: production 751 physical lines (25 removed), which is 1 line over the 750 stop line; 638 without rustdoc (required by `#![warn(missing_docs)]`), comments and blank lines. The line past 750 is part of the 3-line history `model` fix from the final review (below). That fix prevents recorded user data from being overwritten, so I kept it. Split: `diarize.rs` 342, `engine.rs` +277/-19, `runtime.rs` +113/-4, `notes.rs` +14/-2, `lib.rs` +5. Tests: `diarize_tests.rs` 781 lines, plus 46 mechanical `speaker_embedder: None, speaker_profiles: None` lines in 17 existing test files.

Build output: worktree default `C:\Users\user\source\RTT\.worktrees\w4\target` (1.7 GB), left for verification.

## What was built

- `diarize.rs`: the five M3-P constants (`diarize.rs:10-23`); `SpeakerTracker` with `assign` (`:84`), `rename_cluster` (`:165`), `summaries` (`:231`, newest first), `active_confirmed_speaker` (`:248`) and `clear_session` (`:259`). `push_prototype` keeps at most 5 vectors and drops the one most similar to another (`:312`). `DiarizeState` (`:333`) is the engine-owned state.
- `runtime.rs`: `WorkerSpawner::spawn_diarize` defaults to `spawn_io` (`runtime.rs:65`). `ThreadSpawner` gets its own `rtt-diarize` thread (`:111`, `:231`). `PipelineDeps.speaker_embedder` / `speaker_profiles` default to `None`, set together by `.with_diarizer` (`:497`). `dispatch_action` runs `WarmUpDiarizer` / `EmbedSentence` on the diarize lane and `SaveSpeakerProfiles` on the I/O lane (`:1132-1170`).
- `engine.rs`:
  - Start: `store.load()` fills the tracker and forwards its notices. An uncached model sends one `Downloading speaker model (6.5 MB)...` (`engine.rs:1044`). `WarmUpDiarizer` is dispatched with the first input (`:1063`). `DiarizerReady` sends `Speaker separation ready.` only after a download. An error sends one `Speaker separation unavailable: {err}` and diarization stays off, with no retry (`:2016`).
  - When a remote sentence closes, `maybe_dispatch_embedding` (`:1463`, `:1988`) runs `attribution_window` with the attached meter, also with Mic Off, then `system_pcm_16k(from, to, MAX_EMBED_AUDIO_MS)`. Each sentence is embedded once.
  - `SentenceEmbedded` (`:2034`) drops embeddings from other generations and runs `assign`. `apply_speaker_label` (`:2067`) then sends `EntryUpsert` and `Speakers`, labels the note line (`notes.rs:936`), re-records history in place through `append_history_with_speaker_label`, and sets `vault.dirty`.
  - `RenameSpeaker` (`:2047`): `rename_cluster`, then `SaveSpeakerProfiles` and the same label path.
  - `ClearLive` (`:2362`): generation + 1, `clear_session`, `Speakers([])`. Saved profiles are kept.
  - Reply: byte-identical when attribution is off and no selected line has a label (`:2670`). Otherwise the prefix is `Me`, then the label, then `Them` (`:2687`).
  - Vault: the confirmed speaker is search term 0 (`:1957`). Its profile note leads the prompt glossary unless `glossary.json` has that name (`:1884`).
  - Closed-sentence persistence writes `speaker_label` (`:3621`).
- `notes.rs`: note transcript lines carry `speaker_label` (`notes.rs:467`, `:477`).

## Tests added (`tests/diarize_tests.rs`)

Brief item → test:

1. `mic_off_two_remote_speakers_are_separated_in_rows_speakers_reply_and_history` (`:394`)
2. `rename_relabels_past_rows_saves_profiles_and_merges_duplicate_speakers` (`:450`). It also covers: a blank name or an unknown id does nothing, and raw history JSONL keeps `model` after a relabel.
3. `saved_profiles_are_recognized_guessed_or_left_anonymous_by_threshold` (`:516`), `a_noisy_first_take_is_promoted_to_the_profile_on_the_second_take` (`:558`), `profiles_keep_at_most_five_diverse_prototypes` (`:584`)
4. `confirmed_speaker_leads_vault_search_and_injects_profile_note` (`:611`)
5. `clear_live_drops_in_flight_embeddings_and_keeps_saved_profiles` (`:671`)
6. `failed_model_warm_up_notifies_once_and_keeps_translation_and_reply` (`:696`), `model_download_announces_start_and_ready` (`:731`)
7. `without_diarizer_nothing_changes` (`:756`)

## Fixed in the final review

`apply_speaker_label` re-recorded history with model `""`. History keeps only the newest row per `(session, id)`, so a relabel erased the recorded translation model. `SentenceState.persisted_model` (`engine.rs:525`, set at `:3636`) is now reused (`:2087`). With the old `""`, the new assertion fails at `diarize_tests.rs:494`; with the fix, it passes.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Invalid embedding ignored (`diarize.rs:91`, brief) | Embedder returns a zero vector for near-silent audio | That row stays unlabelled |
| One embedding per sentence (`diarize_requested`, `engine.rs:1996`) | A late caption reopens a closed sentence, which closes again | It counts once for its speaker; the label stays |
| No embedding before the model is ready (`engine.rs:1996`) | Talks during the 6.5 MB download | Rows closed before `Speaker separation ready.` stay unlabelled |
| Skip `Speaker::Me` (brief) | Mic captions on, user speaks | Own lines keep `Me` |
| Empty PCM, no dispatch (`engine.rs:2005`, brief) | No system audio in the sentence window | Row unlabelled |
| Stale generation dropped (`engine.rs:2038`, brief) | `ClearLive` while an embedding runs | The cleared screen gets no old label |
| Blank name / unknown cluster does nothing (`diarize.rs:172`, brief) | Submits an empty rename | Nothing changes, no save |
| Profile save failure notice (`runtime.rs:1167`) | `speakers.json` locked or disk full | `Could not save speaker profiles: {err}`; session labels stay |
| Embed error logged at debug only (`runtime.rs:1156`) | Embedder fails on one sentence | That row stays unlabelled, no notice |
| History re-record only for rows already written (`engine.rs:2075`) | The label arrives before the translation finishes | The normal persist writes the label; no duplicate row |

## Left out, and the result

- No backfill of sentences that closed before warm-up finished: they stay unlabelled for the session.
- No warm-up retry (brief): after a failure, diarization stays off until the app restarts.
- No notice for a per-sentence embedding failure: that row stays unlabelled.
- No split or undo after a merge. Naming a speaker `Alice` folds any `Alice?` guess into it (brief 2.1.3), so a wrong guess cannot be separated again in that session.
- `speakers.json` is read once at start: profile notes edited during a session take effect after a restart.

## Objections and notes for the owner

1. `SpeakerTracker::assign` returns `Option<AssignOutcome>` (`diarize.rs:84-90`), not `AssignOutcome`. The brief ignores invalid embeddings, and for those there is no cluster to report.
2. `extract_query_terms` in `vault.rs` is unchanged. The speaker term is inserted at the front at the call site (`engine.rs:1957-1962`), which is the brief's "insert in front" option.
3. `vault.dirty` is set on every label application (`engine.rs:2098`), not only when the active confirmed speaker changes. This makes no extra vault calls: searches are deduplicated by query key (`engine.rs:1966`) and cooldown (`engine.rs:1939`), and every closed sentence already sets it (`engine.rs:1446`). Tracking the previous speaker would add state with no visible effect.
4. The embedding window uses the configured `params` of the attached `SpeakerAttribution` (`engine.rs:1988-2003`), not `SpeakerParams::default()`. With the default config they are the same.
5. `#[allow(clippy::too_many_arguments)]` on `dispatch_action` (`runtime.rs:933`): the diarizer is its 8th argument. Bundling the arguments would change the existing signature used by every action.
6. New profile ids are `spk-{millis}-{n}` (`diarize.rs:183`), so two names created in the same millisecond stay distinct.
7. `clear_session` restarts `Speaker N` numbering but not cluster ids (`diarize.rs:259`). A `RenameSpeaker` from a list rendered before `ClearLive` then matches nothing, instead of renaming a new speaker.
8. Reply with Mic Off: once any selected line has a label, unlabelled remote lines get `Them:` (`engine.rs:2687`), for example lines that closed before the model was ready.

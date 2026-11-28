# W2 보고서 — REVIEW (검토 폴더 제안·승인 확인·병합 M1)

## M1 — 저장·검토 워크플로 (`rtt-notes`) 및 `rtt --merge-reviews`

### 1. 바꾼 파일 (소유 경로: `crates/rtt-notes/**`, `crates/rtt-tui/src/main.rs`)

- `crates/rtt-notes/src/review.rs`
  - R-5 / RV-11: `render_brief_markdown`(Obsidian/로컬 YAML 머리말 + 안내문 + 빈 절 `- None` + 담당자/마감 생략 + `Source: [[...]]`) 및 `render_notion_brief_markdown`(머리말·wikilink 생략, Notion `Status` 안내문) 구현.
  - R-S3: `ReviewStore`(`<data_dir>/notes/reviews.json` 원자적 쓰기, `reviews.json.lock` `create_new(true)` 배타 잠금 및 `STALE_LOCK_AGE = 10분` 경과 잠금 회수).
  - R-S4: `validate_obsidian_rel_path`(빈 경로·제어 문자·절대 경로·Windows 드라이브 접두사·`.`/`..`·비정상 컴포넌트 거부 및 `/` 정규화).
  - R-6~R-16: `ReviewQueue::propose`, `save_local_brief`, `sync`, `sync_detailed`, `pending_count`, `run_merge_reviews`(RV-12 출력 및 종료 코드 판정), `list_review_databases`(`ReviewDbLister`용 `Status` 속성 및 `Pending/Approved/Rejected/Merged` 4개 옵션 검증).
  - R-15: `sanitize_review_error`(API 키·토큰·전체 파일 경로 마스킹 + 120자 제한).
- `crates/rtt-notes/src/lib.rs`
  - `ReviewDbLister for NotesService`를 `list_review_databases`에 연결.
  - `WorkerContext`에 시작 시 리뷰 동기화(`reviews.json` 존재 시), `review_poll_s`(기본 300s, `set_review_poll_s` 변경 시 즉시 깨움) 주기 폴링, `QueuedItem::CheckReviews`(`ReviewTrigger::check_now()`) 처리, `NoteEvent::Brief` 처리(로컬 저장·제안·`send_review_update` UI 푸시, 종료 중에는 로컬 브리프만 플러시), 연속 동기화 실패 시 1회 짧은 `UiUpdate::Notice("Brief failed: …")` 알림(R-15) 배선.
  - `review` 모듈의 공개 항목 re-export 확장.
- `crates/rtt-notes/src/exporter.rs`
  - `extract_obsidian_rel_path`, `fallback_obsidian_rel_path`, `is_name_collision_error`, `extract_notion_handle`, `TempMarkdownFile`의 가시성을 `pub(crate)`로 열어 `review.rs`에서 재사용.
- `crates/rtt-notes/src/storage.rs`
  - `scan_recent_note_json_files`가 `<data_dir>/notes/reviews.json`을 일반 `NoteRecord`로 오인하지 않도록 제외.
- `crates/rtt-tui/src/main.rs`
  - `if cli.merge_reviews` 분기 구현(R-16): 터미널 검사·단일 인스턴스 잠금 이전에 `resolve_data_dir` → `rtt_store::load_config` → `ReviewStore` → `ReviewQueue::new` → `run_merge_reviews` 실행 후 성공 시 `ExitCode::SUCCESS`(0), 일부 실패 시 `ExitCode::FAILURE`(1) 반환.
- `crates/rtt-notes/tests/review_tests.rs` (신규)
  - RT-3, RT-4, RT-5, RT-6(오프라인 가짜 `CliRunner` 전용) 및 NI-R1(`#[ignore]`, 작성만) 추가.
- 기존 프롬프트 4개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`) 및 외부 의존성(`Cargo.toml`/`Cargo.lock`) 미수정.

---

### 2. CLI 호출 표 (모두 `CliRunner` 배열 인자·창 없음·제한 시간 `CLI_TIMEOUT = 30s`, 셸 미경유)

| 상황 | 명령 (인자 배열) | 결과 처리 |
|---|---|---|
| CLI 탐색 (Obsidian / Notion) | `<bin> --version` (`VERSION_TIMEOUT = 5s`) | stdout 접두사(`bitefoundry-obsidian ` / `notion `) 및 종료 코드 0 확인. 없으면 고정 오류 문자열 반환. |
| Obsidian 브리프 제안 (R-6, R-9) | `bitefoundry-obsidian notes create --folder <folder>/Review --vault <vault> --content=<md> --json -- "<title> — Brief[ (N)]"` | JSON `rel_path`(없으면 `<folder>/Review/<title>.md`)를 R-S4 검증 후 `reviews.json`에 `pending` 추가. 충돌 오류면 ` (2)`..` (20)` 재시도; 기존 `pending` 경로는 호출 전 미리 건너뜀(R-9). |
| Obsidian 상태 확인 (R-10) | `bitefoundry-obsidian notes read --vault <vault> --json --full -- <rel_path>` | `summary.frontmatter["rtt-status"]`를 소문자·공백 정리로 판별(`pending`/`approved`/`rejected`). `NOT_FOUND`류 오류면 `gone`으로 전이(R-14). |
| Obsidian 승인 병합 이동 (R-11) | `bitefoundry-obsidian notes move --vault <vault> --json -- <src> <folder>/Decisions/<stem>[ (N)].md` | 이동 성공 시 최종 경로 확정(충돌 시 ` (2)`..` (20)` 재시도, 원본 없음이면 `gone`). |
| Obsidian 병합 후 상태 표시 (R-11) | `bitefoundry-obsidian notes replace --vault <vault> --find "rtt-status: <raw>" --replace "rtt-status: merged" --json -- <dst>` | 최선 시도(best-effort). 실패해도 이동된 파일은 재작성하지 않고 그대로 두며 `reviews.json`을 `merged`로 기록. |
| Obsidian 거절 삭제 (R-13) | `bitefoundry-obsidian notes delete --vault <vault> --yes --json -- <rel_path>` | 성공 시 `rejected` 기록 및 UI/출력 반영; `NOT_FOUND`면 `gone`. |
| Notion 검토 DB 목록 (R-19) | `notion db list --json --limit 100` (+ 필요 시 `notion db get --json -- <db_id>`) | 보관/휴지통 제외. `properties.Status`의 `status`/`select` 옵션에 `Pending`/`Approved`/`Rejected`/`Merged` 4개가 모두 있으면 `valid: true`, 아니면 `valid: false`. |
| Notion 브리프 제안 (R-7, R-9) | `notion db create-item --title "<title> — Brief[ (N)]" --status Pending --body <body_md> --json -- <db_id>` | 응답의 행 `id`를 추출해 `reviews.json`에 `pending` 추가. 동일 제목 `pending` 존재 시 ` (2)`.. 접미사 부여(R-9). |
| Notion 상태 확인 (R-10) | `notion pages get --json --full -- <row_id>` | `archived`/`in_trash` 또는 `NOT_FOUND`면 `gone`. `properties.Status` 이름으로 `Pending`/`Approved`/`Rejected` 판별. |
| Notion 승인 병합 ① 본문 내보내기 (R-12) | `notion pages export --out <tmp_md> --json -- <row_id>` | 사람이 고친 Markdown을 임시 파일(`TempMarkdownFile`, RAII 자동 삭제)에 확보. |
| Notion 승인 병합 ② 최종 페이지 생성 (R-12) | `notion pages create --parent <parent_id> --title "<title> — Brief" --file <tmp_md> --json` | 생성 성공 즉시 `reviews.json`에 `merging { created_page }`를 원자적으로 기록해 3단계 실패 시 중복 생성 방지. |
| Notion 승인 병합 ③ 행 상태 갱신 (R-12) | `notion db update-item --status Merged --json -- <row_id>` | 성공 시 `merged` 기록. 실패 시 `merging { created_page }` 유지하여 다음 동기화 때 ①·②를 건너뛰고 ③만 재시도. |

---

### 3. `notes replace`로 머리말을 못 바꾸는 경우 처리 (R-11)

- `bitefoundry-obsidian 0.4.8`의 `notes replace --help`에서 확인했듯 `notes replace`는 **Markdown 본문(body)**만을 대상으로 동작합니다("Replace a literal string when it occurs exactly once in the Markdown body").
- 따라서 승인 병합 시 `notes move`로 파일을 `<folder>/Decisions/`로 옮긴 뒤 `notes replace --find "rtt-status: <raw>" --replace "rtt-status: merged"`를 최선 시도로 한 번 호출하되, 매치 실패(`NO_MATCH` 등)나 오류가 나더라도 **파일 원문을 읽어 다시 쓰지 않고 이동된 파일 그대로 보존**합니다.
- 이후 `reviews.json`의 해당 제안을 `merged`로 기록하여 더 이상 폴링하지 않으며, 사람이 고친 본문·머리말 내용이 손상되지 않습니다. (`rt4_obsidian_propose_pending_approved_collision_and_replace_fallback`에서 이 경로를 검증함.)

---

### 4. `reviews.json` 예시 (지어낸 값)

```json
[
  {
    "note_id": "20261127-093000",
    "title": "Weekly Planning",
    "created": 1795771800000,
    "backend": {
      "kind": "obsidian",
      "vault": "vault-demo",
      "path": "RTT/Review/Weekly Planning — Brief.md"
    },
    "status": {
      "state": "pending"
    }
  },
  {
    "note_id": "20261127-110000",
    "title": "Product Review",
    "created": 1795777200000,
    "backend": {
      "kind": "notion",
      "db": "db-demo-review",
      "row": "row-demo-42"
    },
    "status": {
      "state": "merging",
      "created_page": "page-demo-99"
    }
  },
  {
    "note_id": "20261127-130000",
    "title": "Ops Triage",
    "created": 1795784400000,
    "backend": {
      "kind": "obsidian",
      "vault": "vault-demo",
      "path": "RTT/Review/Ops Triage — Brief.md"
    },
    "status": {
      "state": "merged"
    }
  }
]
```

---

### 5. 테스트 결과 및 검증 방법

실행 명령: `C:\Users\user\source\RTT\.worktrees\r2`에서 `cargo fmt` 후 `.\scripts\check.ps1` 실행.

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **544 passed, 0 failed, 16 ignored**
  - `rtt-notes` 단위 테스트 (`src/lib.rs` / `review::tests`): **2 passed, 0 failed, 0 ignored**
  - `rtt-notes` 기존 통합 테스트 (`tests/notes_tests.rs`): **15 passed, 0 failed, 1 ignored** (`ni2_...`)
  - `rtt-notes` 신규 리뷰 테스트 (`tests/review_tests.rs`, RT-3~RT-6 + NI-R1): **9 passed, 0 failed, 1 ignored** (`ni_r1_...`)
- `node scripts/sync-version.mjs --check`: 통과 (`0.6.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 119 files`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\r2\target`

#### 미검증 항목

- `NI-R1` (`ni_r1_real_obsidian_temp_vault_review_lifecycle_and_registry_invariant`, `#[ignore]`): 실제 `bitefoundry-obsidian` 바이너리를 호출하는 테스트로 지시서에 따라 작성만 완료(오케스트레이터가 실행 예정) — **미검증**.
- 실제 Notion API/워크스페이스 대상 `db create-item`/`pages get`/`pages export`/`pages create`/`db update-item` 호출(`--status`의 `status`/`select` 속성 호환성 포함): 계획서 5.5·9장 규칙에 따라 미실행 — **미검증**.
- 실제 `%LOCALAPPDATA%\RTT` 경로 대상 `rtt.exe --merge-reviews` 프로세스 직접 실행(사용자 데이터 폴더 비접근 규칙 준수, `run_merge_reviews` 함수 수준에서 RT-6으로 검증) — **미검증**.

---

### 6. 계획과 다르게 한 것 (세부 보완)

- Obsidian `notes create` 호출 시 YAML 머리말이 `---`로 시작해 clap이 옵션 플래그로 오인하는 문제를 막기 위해 `--content`와 값을 분리하지 않고 단일 인자 `--content=<md>`로 전달했습니다.
- Notion 동기화(`sync_notion_proposal`)에서 `ProposalStatus::Merging { created_page: Some(_) }` 복구와 `Rejected`/`Gone` 처리는 내보내기 부모 페이지(`NotesExport::Notion.parent`) 설정이 이후 변경되었더라도 완료될 수 있도록 부모 페이지 조회를 실제 `Approved` 병합 분기 내부로 한정했습니다.
- `NotesService`가 `NoteEvent::Brief`를 종료(`shutdown`) 중에 받으면 외부 CLI로 종료를 지연시키지 않고 로컬 `<id>.brief.md`만 즉시 플러시하도록 했습니다.
- `rtt --merge-reviews`가 `pending 0`이거나 `reviews.json`이 없을 때도 불필요한 잠금 파일 생성·CLI 탐색 없이 `pending 0`을 출력하고 종료 코드 0으로 끝납니다.

---

## M2 — README Review 단락 및 버전 0.7.0

### 1. 바꾼 파일

- `README.md`
  - `## Notes`의 `config.json` 표에 `notes_review`(기본 `true`), `review_poll_s`(기본 `300`, `60`–`3600`) 키 추가.
  - `## Review` 단락 추가: 브리프 생성·검토 후 병합 동작 요약, Obsidian 승인·거절 방법(`<folder>/Review/` 머리말 `rtt-status`를 `approved`/`rejected`로 변경 → `<folder>/Decisions/` 이동 또는 `.trash/` 삭제), Notion 검토 데이터베이스 준비(`Status` 속성에 `Pending`/`Approved`/`Rejected`/`Merged` 네 값 필요, 승인 시 내보내기 부모 페이지 아래 새 페이지 생성 후 `Merged`, 거절 시 행 유지), `rtt --merge-reviews` 헤드리스 실행 및 종료 코드(0/1) 안내.
- `Cargo.toml`
  - `[workspace.package]` 버전을 `0.6.0` → `0.7.0`으로 변경.
- `package.json`
  - `node scripts/sync-version.mjs` 실행으로 버전을 `0.6.0` → `0.7.0`으로 동기화.
- `Cargo.lock`
  - 워크스페이스 내부 크레이트 13개의 버전을 `0.7.0`으로 갱신(외부 의존성 변경 없음).
- `reports/W3-review-captures.md` (**오케스트레이터 승인 예외**)
  - `crates/rtt-tui/tests/review_ui_tests.rs::rt7_captures_80x24_and_52x16_match_report`가 디스크의 캡처 파일과 `APP_VERSION` 렌더링 결과를 완전 일치 비교하여 `0.7.0` 상향 시 실패함.
  - 오케스트레이터에 `question` 보고 후 (A) 승인을 받아 `RTT_UPDATE_CAPTURES=1 cargo test -p rtt-tui --test review_ui_tests rt7_captures_80x24_and_52x16_match_report`로 갱신했으며, `git diff`로 131·156행의 버전 표기(`rtt 0.6.0` → `rtt 0.7.0`) 외 다른 변경이 없음을 확인함. `crates/rtt-tui/tests/review_ui_tests.rs`는 수정하지 않음.

### 2. 검증 결과 (`scripts/check.ps1`)

`git merge main` (`cda97d0` fast-forward) 반영 후 `C:\Users\user\source\RTT\.worktrees\r2`에서 `.\scripts\check.ps1` 실행:

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **565 passed, 0 failed, 17 ignored**
- `node scripts/sync-version.mjs --check`: 통과 (`0.7.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 119 files`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\r2\target`

### 3. 미검증 항목

- 릴리스 빌드(`cargo build --release`), `check-imports`, `npm-smoke`, `NI-R1` 실제 Obsidian 임시 금고 실행, 실제 LLM 브리프 및 실제 Notion DB 확인: 계획서 9장 오케스트레이터 확인 단계 범위로 미실행 — **미검증**.

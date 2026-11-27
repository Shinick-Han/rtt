# RTT 회의 정리 문서 검토 후 반영 계획서 (review-plan)

상태: 초안(2026-11-27). 버전 목표 0.7.0. 구속력 있는 명세. 작업자 지시서: `docs/tasks/W1-review.md`, `W2-review.md`, `W3-review.md`. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 이 문서 6장이 대신한다).

## 1. 목표

회의가 끝나 요약이 만들어지면, rtt가 **결정 사항·할 일·남은 질문**을 정리한 문서(이하 "브리프")를 만들어 Obsidian이나 Notion의 **검토 폴더**에 올린다(풀 리퀘스트처럼). 사람이 그 문서를 읽고 고친 뒤 **승인**하면 rtt가 확정 위치로 옮긴다(병합). **거절**하면 치운다. rtt는 승인되지 않은 문서를 확정 위치에 넣지 않는다.

범위 밖: 다국어 자동 감지, 팀 승인(여러 명), 할 일을 다른 할 일 앱으로 보내기, Notion 데이터베이스 자동 생성(11장 후보).

## 2. 지금 구조 (확인한 사실)

- 노트: `rtt-core/src/notes.rs`(`NoteTaker`, `NoteEvent`, `NotesView`, `NotesExport`, `NotesSettings`), 엔진 `rtt-pipeline`, 저장·내보내기 `rtt-notes`(`NotesService`, `exporter.rs`, `cli.rs`의 CLI 실행기), 프롬프트 `rtt-llm/prompts/{keynotes,summary}_system.txt`. `CONTRACT_VERSION` 6, `SESSION_CONTRACT_VERSION` 5.
- 내보내기 대상: `NotesExport::Obsidian { vault, vault_name, folder }`(기본 폴더 `RTT`), `NotesExport::Notion { parent, parent_title }`.
- `bitefoundry-obsidian` 0.4.8 (오케스트레이터가 임시 금고에서 확인):
  - `notes create <제목> --folder <폴더> --content <md> --json` → `{"created":true,"rel_path":…}`. 내용에 머리말(`---` 블록)을 넣으면 **그대로 보존**한다.
  - `notes read <경로> --json --full` → `summary.frontmatter`에 머리말이 객체로 온다(예: `{"rtt-status":"pending"}`).
  - `notes move <src.md> <dst.md> --json` → `{"moved":true,…}`. 없는 폴더도 만든다.
  - `notes replace --find … --replace … <노트>`(본문 기준, 머리말에 되는지는 미확인), `notes delete <노트> --yes`(금고 `.trash/`로).
  - **주의:** `init <폴더>`는 그 폴더를 금고 목록에 등록하고 **기본 금고로 바꾼다**. 시험에서 쓰지 않는다(5.5 R-T 규칙).
- `notion` 0.4.8: `db list|get|query|create-item --title --status --properties --body|update-item <id> --status --properties`, `pages create --parent --title --file`, `pages export <id> [--out]`, `pages archive <id>`. `--status`가 Notion의 status형과 select형 중 무엇을 다루는지는 미확인(오케스트레이터가 실제 확인, 9장).

## 3. 동작 정의

### 3.1 브리프 만들기

- **R-1 시점**: 노트의 요약이 끝났을 때(`SummaryState::Done`, F8이든 자동 요약이든) 한 번. 같은 노트에 요약을 다시 만들면 브리프도 다시 만든다(3.3 R-9).
- **R-2 입력**: 요약 Markdown, 키노트, 그 노트의 문장(원문+번역, `NOTES_MAX_TRANSCRIPT_CHARS` 안). 모델은 `Notes model`.
- **R-3 출력**: LLM은 JSON만 돌려준다: `{"decisions":[…],"actions":[{"task":…,"owner":…|null,"due":…|null}],"questions":[…]}`. 글은 번역 대상 언어. 말하지 않은 담당자·마감은 지어내지 않고 `null`. JSON이 깨지면 한 번 다시 묻고, 또 깨지면 `ReviewState::Failed`.
- **R-4 빈 브리프**: 결정과 할 일이 모두 없으면 올리지 않고 `ReviewState::Empty`(질문만 있어도 올리지 않는다).
- **R-5 문서 모양**(rtt가 JSON에서 정해진 틀로 만든다):

```markdown
---
rtt-status: pending
rtt-note: <note id>
rtt-created: <RFC 3339>
---

# <노트 제목> — Brief

> Review and edit this document. Set `rtt-status` to `approved` to merge it into <확정 위치>, or `rejected` to discard it.

## Decisions
- …

## Action items
- [ ] <task> — <owner> — due <due>

## Open questions
- …

Source: [[<노트 문서 이름>]]   ← Obsidian만, Notion은 생략
```

  빈 절은 `- None`. 담당자·마감이 없으면 그 부분을 뺀다. 안내 문장(`>`)은 영어 고정 문구(4.6).

### 3.2 검토 폴더에 올리기(제안)

- **R-6 Obsidian**: 검토 폴더 `<folder>/Review`, 확정 폴더 `<folder>/Decisions`(`<folder>`는 지금 내보내기 폴더, 기본 `RTT`). 파일 이름 `<노트 제목> — Brief.md`(겹치면 ` (2)`…). 승인 표시는 머리말 `rtt-status`(`pending` → 사람이 `approved` 또는 `rejected`로 바꾼다; 대소문자·앞뒤 공백 무시).
- **R-7 Notion**: 검토 데이터베이스(사용자가 설정에서 고른 기존 데이터베이스)에 행을 만든다: 제목 `<노트 제목> — Brief`, `Status` = `Pending`, 본문 = R-5에서 머리말을 뺀 Markdown. 승인 표시는 그 행의 `Status`(`Approved`/`Rejected`). 확정 위치는 지금 내보내기 부모 페이지(`NotesExport::Notion.parent`).
- **R-8 내보내기가 꺼져 있으면**: 브리프는 로컬 파일 `notes\\<id>.brief.md`에만 저장하고 검토 흐름은 없다(`ReviewState::Local`). 로컬 브리프는 내보내기 대상과 관계없이 항상 저장한다.
- **R-9 다시 만들기**: 같은 노트의 이전 제안이 아직 `pending`이면 그 문서를 새 내용으로 **바꾸지 않는다**(사람이 고치고 있을 수 있다). 새 문서를 ` (2)`로 올리고 이전 것은 그대로 둔다.

### 3.3 승인·병합·거절

- **R-10 확인 시점**: rtt가 켜져 있는 동안 시작할 때, 그 뒤 5분마다(`review_poll_s`, 기본 300), 설정 탭에서 `Review` 줄을 Enter로 `Check now` 할 때. 확인은 화면을 막지 않는 백그라운드에서. 확인 대상은 `reviews.json`에 `pending`으로 적힌 제안만(금고·데이터베이스 전체를 훑지 않는다).
- **R-11 Obsidian 병합**: `approved` → `notes move <Review/파일> <Decisions/파일>`(이름이 겹치면 ` (2)`) → 머리말 `rtt-status: approved`를 `rtt-status: merged`로(가능하면 `notes replace`, 머리말에 안 되면 `notes read` 원문을 고쳐 다시 쓰는 대신 그대로 두고 `reviews.json`에만 `merged` — 원문을 다시 쓰지 않는다). 사람이 고친 내용은 옮기기만 하므로 그대로 남는다.
- **R-12 Notion 병합**: `Approved` → `pages export <행 id>`(사람이 고친 본문) → `pages create --parent <내보내기 부모> --title <제목> --file <임시 md>` → `db update-item <행 id> --status Merged`. 중간에 끊기면 `reviews.json`의 `merging { created_page }`를 보고 다음 확인 때 이어서 한다(같은 페이지를 두 번 만들지 않는다).
- **R-13 거절**: Obsidian `rejected` → `notes delete <파일> --yes`(금고 휴지통). Notion `Rejected` → 아무것도 지우지 않고 `reviews.json`에 `rejected`(행은 사람이 본 그대로 남김).
- **R-14 사라진 문서**: 검토 문서가 사람 손으로 지워지거나 옮겨졌으면 `reviews.json`에 `gone`, 더는 확인하지 않는다.
- **R-15 실패**: CLI 실패·시간 초과는 다음 확인 때 다시. 연속 실패는 화면에 짧은 문구(4.6), 키·토큰·경로 전체는 쓰지 않는다.
- **R-16 rtt 없이 병합**: `rtt --merge-reviews`는 화면 없이 R-10~R-15를 한 번 돌리고 결과 한 줄씩 출력한 뒤 끝난다(창·소리 없음). 종료 코드: 0 = 처리 완료(할 일이 없어도), 1 = 일부 실패.

### 3.4 화면

- **R-17 노트 영역**: 요약 아래 한 줄로 브리프 상태(4.6 문구): 만드는 중 / 결정·할 일 없음 / `Brief sent for review · Obsidian · RTT/Review` / `Brief merged into RTT/Decisions` / 거절됨 / 실패. 로컬만이면 `Brief saved locally`.
- **R-18 상태 줄**: 승인을 기다리는 제안이 있으면 Live 상태 줄 오른쪽 비용 글자 앞에 `2 in review`(흐린 색, 좁으면 생략).
- **R-19 설정 탭 Notes 구역**: `Review` 줄 하나 추가(`Export to` 아래). 값: `Off` / `On · RTT/Review`(Obsidian) / `On · <데이터베이스 제목>`(Notion) / `On · local only`(내보내기 Off). Enter: Off↔On 전환. Notion에서 On으로 바꿀 때 검토 데이터베이스가 없으면 데이터베이스 고르기 목록(`db list`)을 띄우고, 고른 데이터베이스에 `Status` 속성과 `Pending/Approved/Rejected/Merged` 값이 없으면 고를 수 없게 흐리게 보여 주고 아래에 이유(4.6). On 상태에서 Enter는 `Check now`(R-10)와 Off 중 고르는 작은 목록.
- **R-20** 80×24·52×16에서 줄이 잘리지 않는다. 마우스는 0.6.0 규칙(liveui-plan 4장)을 따른다: 새 줄·목록도 클릭 대상으로 등록.

## 4. 계약 (M0이 `main`에 넣는다)

### 4.1 `rtt-core` (`notes.rs`), `CONTRACT_VERSION` 7

```rust
pub struct ActionItem { pub task: String, pub owner: Option<String>, pub due: Option<String> }
pub struct BriefOutput { pub decisions: Vec<String>, pub actions: Vec<ActionItem>, pub questions: Vec<String> }
impl BriefOutput { pub fn is_empty(&self) -> bool; } // no decisions and no actions (R-4)

pub struct BriefRequest {
    pub title: String,
    pub target: Lang,
    pub summary_markdown: String,
    pub keynotes: Vec<Keynote>,
    pub lines: Vec<NoteLine>,
}

pub trait NoteTaker {        // existing trait gains one method
    fn brief(&self, req: &BriefRequest) -> Result<BriefOutput, LlmError>;
}
// NullNoteTaker::brief -> Err(LlmError::MissingKey)

pub enum NoteEvent {         // existing enum gains one variant
    Brief { id: NoteId, at: Timestamp, brief: BriefOutput },
}

#[derive(Default)]
pub enum ReviewState {
    #[default] Idle,
    Drafting,
    Empty,
    Local,
    Proposed { target: String },   // e.g. "Obsidian · RTT/Review"
    Merged { target: String },     // e.g. "RTT/Decisions" or the Notion parent title
    Rejected,
    Failed { message: String },
}
pub struct NotesView { /* existing fields */ pub review: ReviewState }

pub enum NotesExport {
    Off,
    Obsidian { vault, vault_name, folder },                  // unchanged
    Notion { parent, parent_title,
             #[serde(default)] review_db: Option<String>,
             #[serde(default)] review_db_title: Option<String> },
}
pub struct NotesSettings { /* existing */ pub review: bool }

/// Pending-review count and per-note review state pushed to the UI.
pub struct ReviewStatus { pub pending: usize }
```

옛 `config.json`(`review_db` 없음)은 그대로 읽힌다. 새 `config.json` 키: `notes_review`(bool, 기본 `true`), `review_poll_s`(기본 300, 60~3600).

### 4.2 `rtt-notes` (`review.rs`, 새 파일)

```rust
pub enum ProposalStatus { Pending, Merging { created_page: Option<String> }, Merged, Rejected, Gone, Failed { message: String } }
pub struct Proposal {
    pub note_id: NoteId, pub title: String, pub created: Timestamp,
    pub backend: ProposalBackend,          // Local | Obsidian { vault, path } | Notion { db, row }
    pub status: ProposalStatus,
}
/// Persisted list at `<data_dir>/notes/reviews.json` (atomic write, same rules as notes files).
pub struct ReviewStore { /* load/save */ }

/// Blocking: runs CLIs. Call off the UI thread.
pub struct ReviewQueue { /* runner, store, settings */ }
impl ReviewQueue {
    pub fn propose(&self, id: &NoteId, title: &str, at: Timestamp, brief: &BriefOutput) -> ReviewState;
    pub fn sync(&self) -> Vec<(NoteId, ReviewState)>;   // R-10..R-15
    pub fn pending_count(&self) -> usize;
}
pub fn render_brief_markdown(title: &str, note_id: &NoteId, at: Timestamp, brief: &BriefOutput, merge_target: &str, source_link: Option<&str>) -> String; // R-5
```

`NotesService`가 `NoteEvent::Brief`를 받으면 로컬 `<id>.brief.md`를 쓰고 `ReviewQueue::propose`를 부른다. 상태 변화는 지금 `ExportState`가 화면에 가는 길과 같은 길로 `NotesView.review`와 `ReviewStatus`를 보낸다(M0이 길을 연다).

### 4.3 설정·세션

- `SettingsCommand::SetReview(bool)`, `SettingsCommand::SetReviewDatabase { id, title }`, `SettingsCommand::CheckReviews`, 데이터베이스 목록은 기존 `DestinationLister`와 같은 방식의 `ReviewDbLister`(`list() -> (Vec<Destination 같은 항목>, Vec<String>)`). `SESSION_CONTRACT_VERSION` 6.
- `rtt --merge-reviews`: `rtt-tui/src/cli.rs`에 옵션, 실행은 `rtt-notes`의 `ReviewQueue::sync`.

### 4.4 엔진 (`rtt-pipeline`)

요약이 `Done`이 되면(R-1) `notes_review`가 켜져 있을 때 `NoteTaker::brief`를 백그라운드로 부르고 결과를 `NoteEvent::Brief`로 보낸다. 그동안 `NotesView.review = Drafting`. 빈 브리프는 `Empty`로 끝내고 이벤트를 보내지 않는다. 노트가 지워져도(Ctrl+L) 진행 중인 브리프는 끝까지 만들어 보낸다(이전 노트 id로).

### 4.5 LLM (`rtt-llm`)

새 프롬프트 `prompts/brief_system.txt`(영어 지시문, 출력 언어는 요청의 대상 언어, 3.1 R-3 규칙, 지어내지 않기). 기존 프롬프트 네 개는 고치지 않는다. JSON 모드를 지원하는 공급자는 켜고, 아니면 글에서 첫 `{`~마지막 `}`을 읽는다.

### 4.6 고정 문구 (영어, 화면 그대로)

| id | 문구 |
|---|---|
| RV-1 | `Writing brief…` |
| RV-2 | `No decisions or action items` |
| RV-3 | `Brief sent for review · {target}` |
| RV-4 | `Brief merged into {target}` |
| RV-5 | `Brief rejected` |
| RV-6 | `Brief failed: {message}` |
| RV-7 | `Brief saved locally` |
| RV-8 | `{n} in review` |
| RV-9 | `Review` (설정 줄 이름), `Check now` |
| RV-10 | `Needs a Status property with Pending, Approved, Rejected, Merged` |
| RV-11 | 문서 안내문: `Review and edit this document. Set rtt-status to approved to merge it into {target}, or rejected to discard it.` (Notion은 `Set Status to Approved … or Rejected …`) |
| RV-12 | `--merge-reviews` 출력: `merged {title} -> {target}` / `rejected {title}` / `pending {n}` / `failed {title}: {message}` |

## 5. 영역별 규칙

### 5.1 LLM (W1)
- **R-L1** `brief()` 구현과 `brief_system.txt`. 제한 시간은 요약과 같게. 키·원문을 로그에 쓰지 않는다.
- **R-L2** JSON 읽기는 엄격하게(필드 타입 다르면 실패), 문자열은 앞뒤 공백 정리, 빈 문자열 항목은 버린다.

### 5.2 엔진 (W1)
- **R-E1** 4.4 그대로. 같은 노트에 브리프 요청이 동시에 두 개 돌지 않는다(나중 요약이면 앞 요청 결과는 버리고 새로).

### 5.3 저장·검토 (W2)
- **R-S1** 4.2 전부, R-5~R-16, `rtt --merge-reviews` 실행 몸통.
- **R-S2** CLI 호출은 기존 `cli.rs` 실행기(창 없음, 제한 시간, 출력 정리)를 쓴다. 인자는 배열로 넘기고 셸을 거치지 않는다.
- **R-S3** `reviews.json` 쓰기는 원자적(임시 파일 → 이름 바꾸기). 여러 rtt가 동시에 돌 때를 위해 확인 한 번 동안 `reviews.json.lock`(파일 생성 실패면 이번 확인 건너뜀, 10분 넘은 잠금은 무시).
- **R-S4** Obsidian 경로는 금고 안 상대 경로만. `..`나 절대 경로가 나오면 거부.

### 5.4 화면·설정 (W3)
- **R-U1** R-17~R-20, 설정 명령 처리(`rtt-session/src/settings.rs`), 데이터베이스 고르기 목록.

### 5.5 시험 규칙 (모두)
- **R-T1** 테스트는 가짜 CLI 실행기로만. 실제 Obsidian 금고·Notion에 쓰지 않는다.
- **R-T2** 실제 CLI로 확인해야 하면(만들기만 하는 `#[ignore]` 테스트) 임시 폴더를 직접 만들고 `--vault <임시 폴더 경로>`로만 쓴다. `bitefoundry-obsidian init`, `vaults add/use/remove`는 쓰지 않는다(사용자 금고 목록이 바뀐다). Notion 실제 테스트는 만들지 않는다.

## 6. 소유

| 작업자 | M0 | M1 / M2 |
|---|---|---|
| W1 | 4장 계약 전부(`rtt-core`, `rtt-session-core`, `rtt-store` 설정 키), `rtt-notes/src/review.rs` 뼈대(빈 함수), 4.2의 화면 전달 길 배선, `Cargo` 파일 | M1: `rtt-llm`(새 프롬프트 포함), `rtt-pipeline` |
| W2 | — | M1: `rtt-notes/**`, `rtt-tui/src/cli.rs`의 `--merge-reviews` 부분과 `main.rs`의 호출 한 곳. M2: README(Review 단락), 버전 0.7.0 |
| W3 | — | M1: `rtt-session/src/settings.rs`, `rtt-tui/**`(`cli.rs`·`main.rs` 제외), `rtt-uicommon/**` |

남의 경로나 4장 계약을 바꿔야 하면 `question` 보고. 새 외부 의존성 없음.

## 7. 단계

1. **M0** (W1 혼자): 4장 전부. 앱 동작은 그대로(브리프를 만들지 않음). 오케스트레이터가 `check.ps1` 후 병합.
2. **M1** (W1·W2·W3 병렬). 하나씩 병합, 병합마다 `check.ps1`.
3. **M2** (W2): README Review 단락(무엇을, Obsidian 승인 방법, Notion 데이터베이스 준비 — `Status` 속성과 네 값, `rtt --merge-reviews`), 버전 0.7.0.
4. 오케스트레이터 실제 확인(9장) → 사용자 확인 → 공개.

## 8. 테스트 (네트워크·실제 CLI 없이)

- **RT-1** (W1) `BriefOutput` JSON 읽기: 정상, 담당자 없음, 깨진 JSON 재시도 후 실패, 빈 브리프.
- **RT-2** (W1) 엔진: 요약 Done → 브리프 1회, 리뷰 Off면 없음, Ctrl+L 뒤에도 이전 id로 전달, 겹친 요약.
- **RT-3** (W2) `render_brief_markdown` 고정 출력(머리말, 빈 절 `- None`, 담당자·마감 생략).
- **RT-4** (W2) Obsidian: 제안 → pending 유지 → approved → move+merged, rejected → delete, 사라짐 → gone, 이름 겹침 ` (2)`, R-9.
- **RT-5** (W2) Notion: 제안 → Approved → export·create·update, 중간 끊김 뒤 이어서(페이지 한 번만), Rejected.
- **RT-6** (W2) `reviews.json` 원자적 쓰기·잠금, `--merge-reviews` 출력과 종료 코드, 경로 거부(R-S4).
- **RT-7** (W3) 노트 영역 상태 줄(RV-1~RV-7), 상태 줄 `n in review`, 설정 `Review` 줄과 데이터베이스 고르기(속성 없는 DB 흐림), 마우스 대상, 80×24·52×16 캡처 `reports/W3-review-captures.md`.
- **NI-R1** (W2, `#[ignore]`, 만들기만) 실제 `bitefoundry-obsidian`으로 임시 폴더 금고에서 RT-4 흐름. 오케스트레이터가 돌린다.

## 9. 수용 기준과 확인

1. `scripts/check.ps1` 통과. 기존 프롬프트 네 개 바뀌지 않음.
2. 오케스트레이터 확인:
   - 지어낸 영어 회의 예시로 실제 `gpt-6-luna` 브리프(지어낸 담당자·마감이 없는지).
   - NI-R1(임시 금고, 금고 목록 전후 비교).
   - Notion `db create-item --status`·`update-item --status`가 status형/select형 속성에서 되는지: **사용자가 고른 데이터베이스에서만**, 사용자 확인 후.
   - 릴리스 빌드, `check-imports`, `npm-smoke`.
3. 사용자 확인: 실제 회의 뒤 Obsidian(또는 Notion)에서 검토 → 승인 → 병합.

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 승인은 노트 앱 안에서 표시(Obsidian 머리말 `rtt-status`, Notion `Status` 속성). rtt는 켜져 있을 때 5분마다 확인해서 병합하고, 꺼져 있을 때는 `rtt --merge-reviews`.
- **D-2** 브리프는 요약이 끝날 때 만든다(F8 또는 Ctrl+L 자동 요약).
- **D-3** Obsidian 폴더: 검토 `RTT/Review` → 확정 `RTT/Decisions`.
- **D-4** Notion: 검토용 데이터베이스는 사용자가 미리 만들어 고른다(`Status` 속성, `Pending/Approved/Rejected/Merged`). 확정 문서는 지금 내보내기 부모 페이지 아래에 새 페이지로.
- **D-5** 거절: Obsidian은 금고 휴지통으로, Notion은 행을 그대로 둔다.
- **D-6** 결정·할 일이 하나도 없으면 올리지 않는다.
- **D-7** 0.7.0, 이 PC에서 올리기(웹 승인).

## 11. 다음 후보

- Notion 검토 데이터베이스 자동 생성.
- 승인된 할 일을 Obsidian 할 일 노트·Notion 할 일 데이터베이스에 따로 모으기.
- rtt 안에서 검토 목록 보기·승인.

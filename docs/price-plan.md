# RTT 모델 가격 표시·자동 채우기 계획서 (price-plan)

작성 2026-11-27. 작업자: W8 혼자. 오케스트레이터는 검증, 실제 네트워크 확인, 병합, 공개를 맡는다. 버전 0.4.1.

## 1. 문제 (2026-11-27 확인)

- 앱 기본 가격표(`PriceTable::with_defaults`)에 `gpt-5.4-mini` 하나만 있다. OpenRouter 공급자만 모델 목록에 가격이 같이 와서 저장된다. OpenAI·Gemini·Anthropic 키로 다른 모델을 고르면 상태 줄이 `Cost unknown`이다.
- 모델 고르기 목록의 가격 칸은 `ModelInfo.price`만 본다. `config.json`의 `prices`에 값이 있어도 목록에 나오지 않는다.
- `config.json`에 `prices`가 있으면 기본 가격표를 **대신한다**(`rtt-store` `parse_prices`의 `*target = table`). 그래서 다른 모델 가격을 하나 적으면 `gpt-5.4-mini` 가격이 사라진다.
- 엔진의 `CostMeter`는 시작할 때 가격표를 복사하고 다시 받지 않는다. 설정 탭에서 모델을 바꾸거나 가격이 저장돼도 다시 시작하기 전까지 반영되지 않는다. `unpriced_model_seen`은 한 번 켜지면 세션 끝까지 켜져 있다.

## 2. 범위

바꾸는 것: 가격 찾기(공개 가격 목록), 목록의 가격 표시, 가격 저장, 시작 시 채우기, 비용 계산의 즉시 반영, `prices` 병합 규칙, README 한 단락, 버전 0.4.1.

바꾸지 않는 것: Groq·NVIDIA·직접 입력 공급자의 가격(실제 요금이 OpenRouter 목록과 다르다. `config.json`에 적은 값만 쓴다). 가격을 손으로 입력하는 화면. 화면 배치와 문구(새 화면 문구 없음). `usage.json` 형식.

## 3. 계약

- **P-1 가격 고르는 순서** (모델 고르기 목록의 각 대화 모델, 그리고 저장·비용 계산에 쓰는 값):
  1. 공급자 목록이 준 가격(OpenRouter 공급자)
  2. `config.json`의 `prices.<id>`
  3. 앱 기본 가격표(`PriceTable::with_defaults`)
  4. 공개 가격 목록(P-2, P-3)
  5. 없음 → 가격 칸 비움(지금과 같음)
- **P-2 공개 가격 목록** (`rtt-llm`): `GET https://openrouter.ai/api/v1/models`. Authorization 헤더나 어떤 키도 보내지 않는다. 연결 5 s, 전체 15 s(기존 `LIST_TIMEOUT`), 본문 한도는 기존 `MAX_CATALOG_BODY_BYTES`(지금 응답은 약 0.9 MB). 각 항목의 가격은 기존 `parse_openrouter_price`로 읽는다. id에 `:`가 있는 항목(`:batch` 등)은 버린다. 실패(네트워크, 상태 코드, 파싱)는 `CatalogError`로 돌려주고, 부르는 쪽은 가격 없이 계속한다. 로그에 응답 본문을 쓰지 않는다.
- **P-3 id 맞추기** (`rtt-llm`, 순수 함수 `public_price_key(provider, model_id) -> Option<String>`): 정확히 같은 것만 인정한다.
  - OpenAI: `openai/{id}` (예: `gpt-4o-mini` → `openai/gpt-4o-mini`)
  - Gemini: 앞의 `models/`를 뗀 뒤 `google/{id}` (예: `gemini-3.5-flash` → `google/gemini-3.5-flash`)
  - Anthropic: 끝의 `-YYYYMMDD`(숫자 8개)를 떼고, `숫자-숫자`를 `숫자.숫자`로 바꾼 뒤 `anthropic/{id}` (예: `claude-opus-5-5` → `anthropic/claude-opus-5.5`, `claude-haiku-5-5-20261001` → `anthropic/claude-haiku-5.5`, `claude-sonnet-5` → `anthropic/claude-sonnet-5`)
  - OpenRouter, Groq, NVIDIA, Custom: `None`
- **P-4 언제 받나**: `SettingsController`가 모델 목록을 받는 같은 뒤쪽 작업에서, 공급자가 OpenAI·Gemini·Anthropic이고 목록을 받는 데 성공한 뒤 공개 가격 목록을 한 번 받는다. 실행 동안 메모리에 한 번만 담아 두고 다시 받지 않는다(실패했으면 다음 목록 열기 때 다시 시도). 실패해도 목록은 그대로 열리고, 알림을 띄우지 않는다(로그 경고 한 줄).
- **P-5 `prices` 병합** (`rtt-store`): `config.json`의 `prices`는 기본 가격표 **위에 덮어쓴다**. 같은 id는 `config.json` 값이 이기고, 없는 id는 기본값이 남는다. 잘못된 항목은 지금처럼 건너뛰고 알림.
- **P-6 저장** (설정 탭 적용과 첫 실행 모델 고르기 둘 다, 같은 `SettingsController` 적용 경로): 번역·답변 모델마다
  - OpenRouter 공급자: 지금처럼 목록 가격으로 `prices.<id>`를 쓴다(덮어씀).
  - 그 밖: `config.json`에 `prices.<id>`가 없고 P-1의 3 또는 4에서 가격을 찾았으면 `prices.<id>`를 쓴다. 이미 있으면 건드리지 않는다(사용자가 적은 값이 이긴다).
  - 키 값은 절대 쓰지 않는다(기존 규칙).
- **P-7 시작할 때 채우기**: 키가 있고 공급자가 OpenAI·Gemini·Anthropic이며 현재 번역 또는 답변 모델에 P-1의 1~3으로 가격이 없으면, 화면을 막지 않는 뒤쪽 작업으로 공개 가격 목록을 한 번 받아 P-6 규칙으로 저장하고 P-8로 반영한다. 실패하면 아무것도 하지 않는다(알림 없음). 실제 LLM 호출은 하지 않는다.
- **P-8 바로 반영**: P-6·P-7로 가격이 정해지면 그 뒤의 호출부터 다시 시작하지 않아도 비용에 들어간다. 엔진의 `CostMeter`가 최신 가격표를 쓰게 하는 방법(공유 가격표, 세션 명령 등)은 W8이 고르고 보고서에 적는다. 오늘 합계는 지금처럼 가격이 있는 호출만 더한다.
- **P-9 `Cost unknown`**: `unpriced_model_seen`은 "가장 최근에 기록된 호출의 모델에 가격이 없었다"는 뜻으로 바꾼다. 가격 있는 호출이 기록되면 꺼지고, 상태 줄은 `Today $x.xx`로 돌아온다. 필드 이름과 `StatsSnapshot` 모양, `UNKNOWN_PRICE_TEXT` 문구는 그대로.
- **P-10 목록 표시**: 모델 고르기 목록은 P-1로 정한 가격을 지금의 `format_model_price`(`$in / $out`) 그대로 보여 준다. 화면 배치·문구는 바꾸지 않는다.
- **P-11 README**: `README.md` Supported providers 아래에 짧은 단락: 가격 표시와 비용 계산은 OpenRouter 목록 가격(OpenRouter), 공개 OpenRouter 가격 목록(OpenAI·Gemini·Anthropic, 키를 보내지 않음), `config.json`의 `prices`(USD per 1M tokens, `input`/`cached_input`/`output`, 같은 id는 이 값이 이김) 순서로 정해지고, 가격을 모르는 모델은 `Cost unknown`으로 나온다는 것. 예시 한 줄 포함.
- **P-12 버전**: workspace 0.4.1, `node scripts/sync-version.mjs`.

## 4. 소유 (W8)

`crates/rtt-llm/**`(`prompts/` 수정 금지), `crates/rtt-store/**`, `crates/rtt-session/**`, `crates/rtt-pipeline/**`, `crates/rtt-runtime/**`, `crates/rtt-core/**`(필요할 때만, 계약 타입 추가는 보고서에 적기), `crates/rtt-tui/**`(P-7·P-8 배선과 테스트에 필요한 만큼), 루트 `Cargo.toml`·`Cargo.lock`(버전만), `package.json`(버전만), `README.md`, `reports/W8-price.md`. 새 의존성은 추가하지 않는다.

## 5. 테스트 (네트워크 없이)

- **PT-1** P-3 표의 예시 전부와 반대 경우(Groq id, OpenRouter 공급자, `:batch`, 목록에 없는 id).
- **PT-2** 작은 고정 응답(JSON 픽스처)으로 공개 가격 목록 파싱: 가격 단위(토큰당 → 1M당), `input_cache_read` 없을 때 `cached_input = input`, `:` id 제외, 가격이 음수·문자인 항목 제외.
- **PT-3** P-5: `prices`에 `gpt-4o`만 있어도 `gpt-5.4-mini` 기본 가격이 남는다. 같은 id는 `config.json` 값이 이긴다.
- **PT-4** P-1 순서와 P-10: 가짜 목록(가격 없는 `gpt-4o-mini`) + `config.json` 가격 → 목록 상태에 가격이 붙는다. `TestBackend`로 그린 목록 화면에 `$0.15 / $0.60`이 보인다.
- **PT-5** P-6: 가짜 공개 가격으로 적용하면 없는 id만 `prices.<id>`로 저장되고, 이미 있는 값은 그대로, OpenRouter는 지금 동작 유지. 저장 파일에 키 값이 없다.
- **PT-6** P-7: 가짜 가격 받기 함수로 시작 채우기가 한 번만 돌고, 실패 때 아무것도 저장하지 않는다.
- **PT-7** P-8·P-9: 가격 없는 호출 → `unpriced_model_seen == true`, 가격 반영 뒤 같은 모델 호출 → 금액이 늘고 `false`. 다시 시작 없이.
- **PT-8** `check.ps1` 전체 통과(한글 검사 포함), `git diff main -- crates/rtt-llm/prompts` 비어 있음.

실제 OpenRouter 접속 확인은 `#[ignore]` 테스트 하나(`fetch_public_prices`로 `openai/gpt-4o-mini` 가격이 있는지)만 만들어 두고 W8은 돌리지 않는다. 오케스트레이터가 돌린다.

## 6. 수용 기준

- PT-1~PT-8 통과, 테스트 수는 453 + 새 테스트 수, 실패 0.
- 오케스트레이터 확인: ignore 테스트로 실제 공개 가격 목록 받기, release 빌드, `npm-smoke`, 이 PC의 `config.json`(가격 62개)으로 목록에 가격이 보이는지 사용자 확인.
- 보고 첫 줄 `[W8] PRICE <한 줄 결과> commit=<해시>`.

## 7. 사용자 확인

- npm 공개 전에 파일 목록을 확인받는다.

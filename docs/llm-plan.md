# rtt-llm 결과 처리 helper (llm)

기준: main `12535b1`. 출처: lizard `-Eduplicate` 재측정(2026-11-29), `docs/atlas-review.md` 12.4.

작업자 2명이 `crates/rtt-llm` 안의 서로 다른 파일에서 병렬로 한다. 동작은 바꾸지 않는다.

- **W1** `src/client.rs`: LLM 호출 6개와 요청 본문 함수 6개
- **W2** `src/catalog.rs`: 모델 목록 함수 3개와 가격표 받기

---

## 1. 지금 있는 것 (확인한 사실)

줄 번호는 main `12535b1` 기준이다.

### 1.1 `client.rs` — 호출 6개

| 함수 | 위치 | timeout 필드 | 본문 함수 | 응답 | 뒤처리 |
|---|---|---|---|---|---|
| `translate` | :516 | `translate` | `build_translate_body` :170 | JSON | `clean_translation` |
| `compose` | :591 | `translate` | `build_compose_body` :202 | JSON | `clean_translation` |
| `suggest` | :670 | `reply` | `build_reply_body` :239 | SSE | `parse_reply` |
| `keynotes` | :781 | `keynotes` | `build_keynotes_body` :276 | JSON | `parse_keynotes` |
| `summarize` | :852 | `summary` | `build_summary_body` :317 | SSE | `parse_summary` |
| `brief` | :958 | `summary` | `build_brief_body` :367 | JSON, 1회 재시도 | `parse_brief` |

반복되는 조각은 아래와 같다.

- **(a) 키·취소 확인** — `self.require_key()?` 다음 `if cancel.is_cancelled() { return Err(LlmError::Cancelled); }`. 5곳(:521, :596, :676, :786, :858).
  - `brief`는 cancel 인자가 없다. 자기 `CancelToken::new()`를 만들고 취소 확인 없이 시작한다(:959-962). 이 차이는 그대로 둔다.
- **(b) 보내고 상태 확인** — `post_json(..)?` → `status` → 2xx가 아니면 `handle_non_success`. 6곳(:530-535, :605-610, :685-689, :795-800, :867-871, :967-972).
- **(c) 본문 읽기** — `.limit(MAX_TRANSLATE_BODY_BYTES).read_to_string()`, 실패하면 `map_ureq_error`. 4곳(:537-542, :612-617, :802-807, :974-979).
  - 그 뒤의 취소 확인은 3곳(:544, :619, :809)에 있고 `brief`에는 없다.
- **(d) JSON 판정과 content 꺼내기** — `translate` :548-566, `compose` :623-641, `keynotes` :813-831. 세 곳의 차이는 두 가지뿐이다.
  - 오류 문구의 이름: `invalid translation JSON: {e}`, `invalid compose JSON: {e}`, `invalid keynotes JSON: {e}`
  - warn 로그의 앞부분: `translate id={}`, `compose`, `keynotes`
  - `brief`는 오류 문구와 재시도 흐름이 달라서(:981-1037) 이 모양이 아니다.
- **(e) SSE 읽기** — `suggest` :691-754, `summarize` :873-936. 64줄이 같고, 다른 것은 warn 로그의 앞부분(`reply stream`, `summary stream`)뿐이다.
- **(f) latency 계산** — `u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)`. 6곳(:570, :645, :759, :835, :940, :1013-1014).
- **(g) 요청 본문 끝부분** — `build_*_body` 6개가 모두 `root`에 `model`·`messages`를 넣고, 스트리밍이면 `stream`·`stream_options`를 넣고, extra 중 예약 키가 아닌 것을 넣은 뒤 직렬화한다.
  - 예약 키는 두 벌이다. `translate`·`compose`는 `model`, `messages`(:193, :230). 나머지 넷은 `model`, `messages`, `stream`, `stream_options`(:264-267, :305-308, :355-358, :408-411).
  - `keynotes`와 `brief`는 스트리밍이 아니지만 stream 키를 거른다. `translate`·`compose`는 extra의 `stream`을 그대로 보낸다.
  - `brief`는 JSON 모드를 지원하는 provider(`OpenAi`, `Gemini`, `Groq`, `OpenRouter`, :1046)에서 `response_format`을 extra보다 먼저 넣는다(:402-406). 그래서 extra에 `response_format`이 있으면 extra가 이긴다.
  - serde_json의 `preserve_order`가 꺼져 있어서 `Map`은 키 순으로 직렬화된다. 키를 넣는 순서는 출력 바이트를 바꾸지 않는다. 하지만 같은 키를 나중에 넣은 쪽이 이긴다는 점은 결과를 바꾼다.

### 1.2 `client.rs` — 로그

모두 target이 `rtt_llm::client`다. 규칙 C-SEC-4에 따라 메타데이터만 남긴다.

- warn: :487 429, :510 HTTP 상태, :554·:564 translate, :629·:639 compose, :735 reply stream, :819·:829 keynotes, :917 summary stream, :983-1034 brief 6개, :1112 transport, :1134 stream I/O
- debug: :455 재연결, 성공 메타데이터 6개(:573, :648, :761, :838, :943, :1016)

### 1.3 `catalog.rs`

- **(h) GET 보내고 상태 확인** — 4곳. 차이는 URL과 인증 헤더뿐이다.
  - `list_openai_compat` :375-388, `Authorization: Bearer ..`
  - `list_anthropic` :431-445, `x-api-key`와 `anthropic-version`
  - `list_openrouter`의 `/key` :486-499와 `/models` :505-518, 둘 다 Bearer
  - 실패하면 `read_error_body` → `map_http_error`(:942). `/key`가 성공하면 본문을 비우고(:501) 다음으로 간다.
- **(i) 목록 본문 읽기** — `.limit(MAX_CATALOG_BODY_BYTES).read_to_string()`. 4곳(:287-292 `fetch_public_prices_from`, :390-395, :447-452, :520-525).
- **(j) 목록 JSON 판정** — 오류 문구 `Could not read model list response: {e}`. 3곳(:397-403, :454-460, :527-533). 타입은 `OpenAiModelsResponse` 둘, `OpenRouterModelsResponse` 하나.
- **(k) 네트워크 오류** — `CatalogError::Network("Check your internet connection.".to_string())`가 12곳(:272, :292, :337, :382, :395, :439, :452, :493, :512, :525, :839, :870).
- 그대로 두는 것: `fetch_public_prices_from`의 상태 매핑(:274-285, 자체 문구), `probe_model`의 POST(:329-337), `read_probe_*`(다른 크기 제한과 문구).
- `catalog.rs`에는 로그가 없다.

### 1.4 테스트

- `rtt-llm`의 테스트는 65개다(`#[ignore]` 실제 API 테스트 포함). 통합 테스트 5개 파일이 각자 `TcpListener` 가짜 서버를 갖고 있다.
- 호출별로 보는 사례가 다르다.
  - 429·500은 `llm_tests.rs`에서 `translate`와 `suggest`로만 본다. `compose`·`keynotes`·`summarize`·`brief`의 429·500 테스트는 없다.
  - 로그를 잡는 테스트는 `a2_4_key_never_leaks_in_any_error_debug_or_log` 하나다. 이 테스트는 키가 새지 않는지만 보고, 문구는 비교하지 않는다.
  - 요청 본문은 `body_json()`으로 몇 개 키만 확인한다. 호출별 예약 키 거르기를 전부 확인하는 테스트는 없다.
- `catalog_tests.rs`는 provider별 목록 파싱(`c_t1`), probe 단계(`c_t3`), URL 거부와 키 가리기(`c_t4`/`c_t5`), 가격표(`pt2`)를 본다. 상태 코드별 오류는 `catalog.rs` 안의 단위 테스트가 `map_http_error`만 직접 부른다.

## 2. 바뀌는 것

helper는 모두 각 파일 안의 private 항목이다. 이름은 바꿔도 되지만 역할은 이대로다.

### 2.1 W1 — `client.rs`

- **L-1** `fn begin_call(&self, cancel: &CancelToken) -> Result<&ApiKey, LlmError>`
  - `require_key()?` 다음 취소 확인. (a)의 5곳이 쓴다. `brief`는 지금처럼 `require_key()?`만 쓴다.
- **L-2** `fn send_checked(&self, body: &[u8], timeout: Duration, api_key: &ApiKey, cancel: &CancelToken) -> Result<Response<Body>, LlmError>`
  - `post_json` → 2xx가 아니면 `Err(self.handle_non_success(..))`. (b)의 6곳이 쓴다.
- **L-3** `fn read_body_text(resp: &mut Response<Body>, api_key: &ApiKey, cancel: &CancelToken) -> Result<String, LlmError>`
  - (c)의 읽기. `brief`와 L-4가 쓴다.
- **L-4** `fn read_chat_content(resp, api_key, cancel, json_label: &str, log_ctx: &str) -> Result<(String, Option<ApiUsage>), LlmError>`
  - L-3 → 취소 확인 → (d)의 JSON 판정과 content 꺼내기. `translate`·`compose`·`keynotes`가 쓴다.
  - `json_label`은 `translation`/`compose`/`keynotes`, `log_ctx`는 `translate id={id}`/`compose`/`keynotes`다. 나오는 문구는 지금과 글자까지 같아야 한다.
- **L-5** `fn read_sse_text(resp: Response<Body>, api_key, cancel, on_delta: &mut dyn FnMut(&str), log_label: &str) -> Result<(String, Option<ApiUsage>), LlmError>`
  - (e)의 루프 전체. `suggest`(`reply stream`)와 `summarize`(`summary stream`)가 쓴다.
- **L-6** `fn elapsed_ms(started: Instant) -> u32`. (f)의 6곳이 쓴다.
- **L-7** 요청 본문 helper 둘과 예약 키 상수 둘.
  - `fn chat_root(model: &str, messages: Vec<Value>, stream: bool) -> Map<String, Value>`: `model`, `messages`를 넣는다. `stream`이면 `stream: true`와 `stream_options: {include_usage: true}`도 넣는다.
  - `fn finish_body(root: Map<String, Value>, extra: &BTreeMap<String, Value>, reserved: &[&str]) -> Result<Vec<u8>, LlmError>`: 예약 키가 아닌 extra를 넣고 직렬화한다. 직렬화 오류 문구는 지금 것(`failed to serialize request: {e}`)이다.
  - `translate`·`compose`는 `["model", "messages"]`, 나머지 넷은 네 키 목록을 쓴다.
  - `brief`는 `chat_root` → `response_format` → `finish_body` 순서를 지킨다(extra가 이긴다).
- (d)의 `brief` 재시도 흐름, `post_json`, `handle_non_success`, `map_*_error`, 각 호출의 뒤처리와 debug 로그는 손대지 않는다.

### 2.2 W2 — `catalog.rs`

- **K-1** `fn network_error() -> CatalogError`: (k)의 12곳이 `.map_err(|_| network_error())`로 쓴다.
- **K-2** `fn get_checked(agent: &Agent, url: &str, headers: &[(&str, &str)], key: &ApiKey) -> Result<Response<Body>, CatalogError>`
  - `LIST_TIMEOUT`으로 GET, 헤더를 받은 순서대로 붙인다. 실패하면 K-1, 2xx가 아니면 `read_error_body` → `map_http_error`.
  - (h)의 4곳이 쓴다. `/key` 응답을 비우는 :501은 부르는 쪽에 남긴다.
- **K-3** `fn read_catalog_text(resp: &mut Response<Body>) -> Result<String, CatalogError>`: (i)의 4곳이 쓴다.
- **K-4** `fn parse_model_list<T: DeserializeOwned>(raw: &str, key: &ApiKey) -> Result<T, CatalogError>`: (j)의 3곳이 쓴다.

## 3. 계약 (W1·W2 공통)

- **C-1 결과가 같다.** 서버가 어떻게 응답하든 돌려주는 값이 지금과 같다.
  - `Ok`면 모든 필드. 다만 `latency_ms`는 값이 아니라 있는지만 본다.
  - `Err`면 변형과 안의 문자열 전체
- **C-2 요청이 같다.** 호출마다 보내는 요청의 수, 순서, method, path, 헤더, 본문 JSON이 지금과 같다. 예약 키 거르기와 "extra가 이긴다" 규칙(1.1 g)도 포함한다.
- **C-3 로그가 같다 (W1).** target이 `rtt_llm`으로 시작하는 기록의 (level, target, 문구) 순서가 지금과 같다. 숫자인 `latency_ms=` 값만 빼고 비교한다.
  - helper는 `client.rs` 안에 둔다. 다른 모듈로 옮기면 target이 바뀐다.
  - 새 로그를 더하지 않는다. 로그에 키, 자막, 노트 글을 넣지 않는다(C-SEC-4).
- **C-4 순서가 같다 (W1).**
  - 키 확인이 취소 확인보다 먼저다.
  - 취소 확인의 자리는 지금과 같다: 시작할 때, SSE 줄마다 읽기 전과 뒤, JSON 본문을 읽은 뒤(3곳).
  - `on_delta`는 비어 있지 않은 delta마다 누적 문자열로 한 번씩 불린다.
  - `_guard`는 지금과 같은 자리에서 등록하고 호출이 끝날 때까지 살아 있다.
  - 호출마다 쓰는 timeout 필드는 1.1 표와 같다.
- **C-5 공개 API가 그대로다.** `pub`·`pub(crate)` 항목의 이름과 시그니처를 바꾸지 않는다.
- **C-6 고정 테스트를 먼저 깐다.** M1에서 만든 테스트 파일은 M2에서 한 글자도 바꾸지 않는다. 기존 테스트(`client.rs`·`catalog.rs`의 `tests` 모듈과 `tests/`의 기존 파일 5개)도 바꾸지 않는다.
- **C-7 금지**
  - 자기 소유(지시서) 밖의 파일 수정. W1은 `catalog.rs`를, W2는 `client.rs`를 건드리지 않는다. `transport.rs`, `key.rs`, `parse.rs`, `prompts.rs`도 바꾸지 않는다.
  - `Cargo.toml` 변경, 의존성 추가, `#[allow(..)]` 추가
  - 오류 문구, 로그 문구, 헤더, 상수 값 변경
  - 실제 API 호출. `RTT_LIVE_TEST`를 켜거나 `--ignored`로 돌리지 않는다. 가짜 서버는 `127.0.0.1`에만 연다. 테스트 키는 `sk-pin-..` 같은 가짜 문자열을 쓰고, 환경 변수나 레지스트리의 키를 읽지 않는다.
  - push, merge, `npm publish`, `npm login`

## 4. 단계

두 작업자 모두 M1(고정) → M2(helper) 순서다. 기대값은 지금 코드를 돌려 나온 값을 리터럴로 적는다. 검사할 코드로 기대값을 계산하지 않는다. 단, 시스템 프롬프트 문자열은 공개 함수(`translate_system_prompt` 등)로 만들어도 된다.

가짜 서버(`MockServer`, `read_http_request`, 응답 쓰기 함수)는 기존 테스트 파일에서 새 파일로 복사해 쓴다. 기존 파일에서 가져다 쓰도록 고치지 않는다.

### 4.1 W1 M1 — 호출을 고정한다

- 새 파일 둘:
  - `crates/rtt-llm/tests/client_pin_tests.rs`: 가짜 서버로 공개 API(`OpenAiClient`와 trait 메서드)를 부른다. 테스트 함수 이름은 모두 `pin_client_`로 시작한다.
  - `crates/rtt-llm/src/client/pin_tests.rs`: `client.rs` 끝에 `#[cfg(test)] mod pin_tests;` 한 줄을 더해 private 본문 함수를 직접 부른다. 제품 코드는 그 밖에 바꾸지 않는다.
- 로그는 새 통합 테스트 파일 안의 capture logger로 잡는다. 기록마다 thread id, level, target, 문구를 남기고, 테스트는 자기 thread의 기록만 본다. 테스트가 병렬로 돌기 때문이다.
- 통합 테스트 사례 (T=translate, C=compose, S=suggest, K=keynotes, M=summarize, B=brief):

| 번호 | 호출 | 상황 | 비교 |
|---|---|---|---|
| P-1 | T, C, K | 200 정상. extra에 예약 키 4개와 일반 키 하나 | 반환값, 요청(method, path, `authorization`, `content-type`, 본문 JSON), 로그 |
| P-2 | S, M | 200 SSE: 주석 줄, `data:`(공백 없음), 빈 payload, 빈 delta, usage 청크, `[DONE]` 뒤에 더 있는 줄 | 반환값, `on_delta`에 넘어온 문자열 목록, 요청, 로그 |
| P-3 | B | 200, 첫 시도에 성공 | 반환값, 요청 1건, 로그 |
| P-4 | 6개 | 키 없음 | `MissingKey`, 요청 0건, 로그 없음 |
| P-5 | T, C, S, K, M | 미리 취소한 token | `Cancelled`, 요청 0건 |
| P-6 | T, C, S, K, M | 키 없음과 미리 취소를 함께 | `MissingKey` |
| P-7 | 6개 | 429와 `Retry-After: 2` | `RateLimited { retry_after_ms: Some(2000) }`, 로그 |
| P-8 | 6개 | 500, 본문에 테스트 키 문자열 | `Api { status, message }` 리터럴(키가 가려진 상태), 로그 |
| P-9 | T, C, K | 200, 깨진 JSON | `BadResponse(..)` 리터럴, 로그 |
| P-10 | T, C, K | 200, `choices`가 비었을 때와 `content`가 없을 때 | `BadResponse(..)`, 로그 |
| P-11 | S, M | SSE 중간에 깨진 청크 | `BadResponse(..)` 리터럴, 그때까지의 `on_delta` 목록, 로그 |
| P-12 | M | SSE 정상인데 내용이 없음 | `Err` 리터럴 |
| P-13 | B | 첫 시도 실패 3종(깨진 envelope, content 없음, brief JSON 형식 틀림) × 두 번째가 성공 / 같은 실패 = 6사례 | 반환값, 요청 2건과 두 번째 본문, 로그 |
| P-14 | 6개 | 그 호출의 timeout 필드만 300 ms, 나머지는 10 s. 서버는 1.5 s 뒤에 응답 | `Timeout` |

- 단위 테스트 사례(`client/pin_tests.rs`):

| 번호 | 대상 | 상황 | 비교 |
|---|---|---|---|
| U-1 | `build_*_body` 6개 | provider `Custom`과 `OpenAi` 각각. extra에 예약 키 4개, 일반 키, `response_format` | 본문 JSON 전체, 그리고 본문 바이트가 `serde_json::to_vec(&기대값)`과 같음 |
| U-2 | `build_brief_body` | `retry_hint` true / false | 본문 JSON 전체 |

- 사례를 만들 수 없는 분기가 있으면 억지로 만들지 않는다. 보고서에 "고정 못 함"으로 적는다.
- 커밋 메시지: `w1: pin llm client calls with tests`. 진행 보고에 커밋 해시와 사례 수를 적는다.

### 4.2 W1 M2 — helper로 바꾼다

- 2.1의 L-1~L-7을 두고 1.1의 자리를 바꾼다.
- 다 바꾸고 나면 `client.rs` 제품 코드에서 아래 글자열이 각각 helper 안 한 곳에만 있어야 한다. 다른 곳에 남겨야 하면 이유를 보고서에 적는다.
  - `read_until(b'\n'` (L-5)
  - `MAX_TRANSLATE_BODY_BYTES)` 읽기 (L-3)
  - `handle_non_success(resp` 호출 (L-2)
  - `unwrap_or(u32::MAX)` (L-6)
  - `serde_json::to_vec(&Value::Object(root))` (L-7)
- 커밋 메시지: `w1: share llm client call helpers`.

### 4.3 W2 M1 — 목록과 가격표를 고정한다

- 새 파일 `crates/rtt-llm/tests/catalog_pin_tests.rs`. 공개 API(`rtt_llm::catalog::{list_models, fetch_public_prices_from, probe_model}`)를 가짜 서버로 부른다. 테스트 함수 이름은 모두 `pin_catalog_`로 시작한다. 제품 코드는 바꾸지 않는다.
- 사례:

| 번호 | 대상 | 상황 | 비교 |
|---|---|---|---|
| K-P1 | `list_models` `Custom` | 200 정상, 빈 id와 공백 id 포함 | 반환값 전체, 요청(path, 헤더) |
| K-P2 | `list_models` `Gemini` | 200, `models/` 접두어 | 반환값 전체 |
| K-P3 | `list_models` `Anthropic` | 200 정상 | 반환값, path `/v1/models?limit=1000`, `x-api-key`, `anthropic-version`, `authorization` 없음 |
| K-P4 | `list_models` `OpenRouter` | 200 정상, 가격 포함 | 반환값, 요청 2건의 순서(`/v1/key` → `/v1/models`)와 헤더 |
| K-P5 | 위 4개 GET 자리(OpenAI 계열, Anthropic, OpenRouter `/key`, OpenRouter `/models`) | 401, 403, 404, 429, 500(JSON `error.message`에 테스트 키), 502(빈 본문) | 변형과 문구, 요청 수(`/key` 실패면 1건) |
| K-P6 | 세 목록 | 200, 깨진 JSON | `Other(..)` 리터럴 |
| K-P7 | 세 목록, 가격표, `probe_model` | 연결 거부(빈 포트) | `Network("Check your internet connection.")` |
| K-P8 | 세 목록, 가격표 | 200인데 본문이 `Content-Length`보다 짧게 끊김 | `Network(..)` |
| K-P9 | `fetch_public_prices_from` | 200 정상, 401, 403, 404, 429, 500, 깨진 JSON | 반환값 또는 변형과 문구, `authorization` 헤더 없음 |
| K-P10 | `probe_model` | Translate 200 정상, Reply SSE 정상 | `extra`, 요청 수 (`latency_ms`는 제외) |

- 커밋 메시지: `w2: pin llm catalog requests with tests`.

### 4.4 W2 M2 — helper로 바꾼다

- 2.2의 K-1~K-4를 두고 1.3의 자리를 바꾼다.
- 다 바꾸고 나면 `"Check your internet connection."`은 K-1 안 한 곳에만, `MAX_CATALOG_BODY_BYTES)` 읽기는 K-3 안 한 곳에만 있어야 한다.
- 커밋 메시지: `w2: share llm catalog request helpers`.

### 4.5 완료 조건 (각자)

- `scripts\check.ps1` 통과 (fmt, clippy `-D warnings`, test, sync-version, check-hangul, check-deps)
- 테스트 이름 목록(`cargo test --workspace -q -- --list`): main의 이름이 하나도 빠지지 않는다. 늘어난 이름은 W1이면 `pin_client_`로 시작하는 것과 `client::pin_tests::` 아래 것뿐, W2면 `pin_catalog_`로 시작하는 것뿐이다.
- `git diff --stat main`에 소유 밖 파일이 없다.
- 보고서(`reports/W1-llmclient.md`, `reports/W2-llmcatalog.md`)를 커밋한 뒤 완료 보고

## 5. 오케스트레이터 검증

- **V-1** M1 diff를 본다. 제품 코드 변경이 W1은 `mod pin_tests;` 한 줄뿐, W2는 0줄이어야 한다. M1 커밋에서 pin 테스트를 직접 돌린다.
- **V-2** M1→M2에서 pin 테스트 파일과 기존 테스트가 0줄 바뀌었는지 본다.
- **V-3** 문자열 대조. main과 M2에서 `client.rs`·`catalog.rs`의 문자열 리터럴을 뽑는다. 사라진 리터럴마다 helper 인자로 같은 문구가 만들어지는지 읽어서 확인한다(C-3). 예: `"invalid translation JSON: {e}"` → `"invalid {json_label} JSON: {e}"` + `"translation"`.
- **V-4** 뮤테이션. 별도 검증 checkout과 별도 `target`에서 하나씩 넣고, 매번 pin 테스트가 하나 이상 실패하는지 본다.
  - W1:
    - L-5에서 `on_delta`를 부르지 않음
    - `compose`가 `timeouts.reply`를 씀
    - `keynotes`가 두 키 예약 목록을 씀
    - L-1에서 취소 확인을 뺌
    - `brief`에서 `response_format`을 extra 뒤에 넣음
    - `translate`의 `log_ctx`에서 id를 뺌
  - W2:
    - K-2가 헤더를 첫 번째만 붙임
    - K-2가 상태 확인을 건너뜀
    - K-1 문구의 마침표를 뺌
    - K-4 문구 앞부분을 바꿈
- **V-5** 작업 worktree에서 `check.ps1`과 테스트 이름 목록을 직접 확인한다. 두 브랜치를 merge한 뒤 main에서 `check.ps1`, 릴리스 빌드, `check-imports`(DLL 15개), `npm-smoke`(5/5)를 돌린다.

## 6. 범위 밖

### 6.1 파일을 넘는 중복 (두 작업자의 소유가 갈려서 뺌)

- `json_message`: `client.rs:1061`과 `catalog.rs:823`이 같다.
- 응답 struct: `client.rs:1156-1210`과 `catalog.rs:1021-1055`. `catalog.rs` 쪽에는 `usage`가 없어서 그대로 합칠 수 없다.
- `build_probe_body`(`catalog.rs:767-821`)의 extra 거르기와 L-7
- SSE 읽기: `read_probe_reply_non_empty`(`catalog.rs:858-926`)는 취소 확인이 없고, SSE가 아닌 응답으로 다시 읽는 길이 있어서 L-5와 다르다.

이번 라운드가 끝난 뒤 한 작업자가 `src/wire.rs` 같은 공용 모듈로 모으는 것을 다음 후보로 둔다.

### 6.2 테스트 가짜 서버

통합 테스트 파일 5개가 각자 가짜 서버를 갖고 있고, 이번에 2개가 더 생긴다. `tests/support/` 공용 모듈로 모으는 것은 테스트만 바꾸는 별도 작업이다.

### 6.3 그대로 두는 것

- `brief` 재시도 흐름(:965-1042): 실패 종류마다 로그 문구가 달라서 helper로 묶으면 오히려 읽기 어렵다.
- 지난번에 추린 작은 후보: `rtt-pipeline/src/notes.rs`의 `apply_ending_*_result` 꼬리, `rtt-tui/src/screens/live/render.rs`의 기록 렌더 끝 31줄, `docs/exporter-plan.md` 6.2

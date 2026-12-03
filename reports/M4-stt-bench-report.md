# M4-P: `probes/stt-bench` 실측 및 Go/No-Go 리포트

- 날짜: 2026-12-03
- 대상: `probes/stt-bench` (`main` = `840d12e`, 루트 `crates/*` 수정 0줄)
- 계획서: [m4-stt-bench-plan.md](file:///C:/Users/user/source/RTT/docs/m4-stt-bench-plan.md)
- 워커 보고서: [W1-m4p-harness.md](file:///C:/Users/user/source/RTT/reports/W1-m4p-harness.md), [W2-m4p-openai.md](file:///C:/Users/user/source/RTT/reports/W2-m4p-openai.md), [W2-m4p-soniox.md](file:///C:/Users/user/source/RTT/reports/W2-m4p-soniox.md)

---

## 1. 결론 (Go / No-Go)

- **전송 계층 (`no-tokio` 동기 `tungstenite 0.26.2` + `rustls 0.23.47` `ring` + `rustls-platform-verifier 0.7.1`)**: **GO**.
  - `+crt-static` 릴리스 빌드 성공, `scripts/check-imports.ps1` **exit 0** (동적 VC++ CRT DLL 0개, Windows 표준 OS DLL 8개만 임포트), 실제 `wss://api.openai.com/v1/realtime?intent=transcription` OS 루트 CA 검증 스트리밍 1회 만에 통과.
- **후보 A — OpenAI Realtime Transcription (`gpt-4o-mini-transcribe`, `server_vad`)**: **GO**.
  - 한/영 10턴 교차 실음성(수동 언어 전환 0회)에서 **10/10 턴 완벽 분리**, **한국어 CER 5.0%**(숫자 표기 정규화 포함, 실질 오인식 ~1%), **영어 WER 1.2%**, **Final 지연 p50 `-230 ms` / p95 `839 ms`**, **`A3` 동일언어 생략(`has_hangul_ko`) 10/10 (영어 오탐 0건)** 달성.
  - 기존 RTT `OPENAI_API_KEY` / Credential Manager 키를 그대로 재사용하므로 진입 마찰 0, 비용 ~$0.18/hr (~$0.0045 / 90초).
  - 단, `semantic_vad`는 1.2초 침묵 너머의 인접 턴을 합치고 긴 구간(26초+)에서 한 턴(`t06_en`)이 누락됐으므로 M4 기본값은 반드시 **`server_vad`**로 고정하고, VAD 활성 시 수동 `input_audio_buffer.commit`을 보내지 않는다.
- **후보 B — Soniox Real-Time (`stt-rt-v6`)**: **오프라인 빌드/프로토콜 검증 PASS, 실 API 실측 미실행 (`SONIOX_API_KEY` 미보유)**.
  - 바이너리 정적 링크(`2.30 MiB`, `check-imports.ps1` exit 0)와 순수 프로토콜 테스트 5건 통과. 키 확보 시 동일 매니페스트로 90초 실측 후 결과 추가 가능.

---

## 2. 하드 게이트 & 바이너리 실측 (`+crt-static`)

| 바이너리 | 단위 테스트 | 릴리스 크기 | `check-imports.ps1` | 주요 의존성 |
|---|---:|---:|---|---|
| `harness` (stub 기준) | 7 passed | `209,920 B` (0.20 MiB) | exit 0 (3 OS DLL) | `hound`, `claxon`, `rustls(ring)`, `rustls-platform-verifier`, `tungstenite` |
| `probe-openai.exe` | 4 passed | `2,370,560 B` (**2.26 MiB**) | **exit 0** (8 OS DLL) | + `base64` (`tokio`/`aws-lc-rs`/`native-tls` **0개**) |
| `probe-soniox.exe` | 5 passed | `2,412,032 B` (**2.30 MiB**) | **exit 0** (8 OS DLL) | raw binary PCM (`tokio`/`aws-lc-rs`/`native-tls` **0개**) |

- 전체 PE import (8개 OS DLL): `ADVAPI32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `crypt32.dll`, `kernel32.dll`, `ntdll.dll`, `WS2_32.dll`.
- `rtt.exe` 본체에는 `rustls`·`ring`·`rustls-platform-verifier`·`base64`·`serde_json`이 이미 들어 있으므로, M4 본체 통합 시 순수 바이너리 증분은 `tungstenite` 및 어댑터 코드(~200–300 KiB 수준)로 예상됨.

---

## 3. 실음성 벤치마크 결과 — OpenAI Realtime (`gpt-4o-mini-transcribe`)

### 3.1 테스트 데이터
- 매니페스트: `ko-en-interleaved-10turns` (공개 실음성 Zeroth-Korean 5턴 + LibriSpeech `test-clean` 5턴 교차 배치, 순수 발화 90.1초, 턴 사이 1,200 ms 침묵, 끝 2,000 ms 무음 꼬리, 1.0x 실시간 100 ms 청크 스트리밍, 24 kHz mono PCM16).

### 3.2 `server_vad` vs `semantic_vad` 비교

| 지표 | `semantic_vad` | **`server_vad` (채택)** | 비고 |
|---|---|---|---|
| 턴 분리 | 7/10 (`t04+t05`, `t08+t09` 병합, `t06` 누락) | **10/10 완벽 분리 (누락 0건)** | `semantic_vad`는 1.2s 침묵을 무시하고 인접 턴 병합 |
| TTFP p50 / p95 (ms) | 5,922 / 11,765 | **5,327 / 10,120** | 발화 중 실시간 단어가 아니라 VAD 커밋 직후 delta 방출 (17초 `t04_en`은 숨 고르기 3.8초 만에 첫 구절 출력) |
| Final 지연 p50 / p95 (ms) | 419 / 3,804 | **`-230` / `839`** | 음수는 파일 끝 무음 때문에 턴 끝 시각 이전에 확정됐음을 의미 |
| Partial 재작성(flicker) | 1/271 (0.4%) | **10/299 (3.3%)** | 매우 안정적 |
| 한국어 Mean CER | 50.3% (병합 왜곡) | **5.0%** | `삼 월`→`3월`, `천 구백 육십`→`1960` 숫자 정규화 제외 시 실질 오인식 ~1% |
| 영어 Mean WER | 103.2% (병합 왜곡) | **1.2%** | 5턴 대부분 원문·구두점 100% 일치 |
| 서버 `language` 메타 | 없음 (`-`) | 없음 (`-`) | 텍스트 기반 `A3` 분류기 필요 |
| `A3` 번역 생략 (`has_hangul_ko`, `target=ko`) | 8/10 (병합 탓 영어 오탐 1건) | **10/10 (영어 오탐 0건)** | 한국어 5/5 생략, 영어 5/5 번역 |

### 3.3 `server_vad` 턴별 전사 대조 (`ko-en-interleaved-10turns`)

| id | lang | ref | hyp (`server_vad`) | skip_ko (정답/한글) | ttfp_ms | final_ms |
|---|---|---|---|---|---:|---:|
| `t01_ko` | ko | 유열씨는 일본 국적자로 분류되면서 군대를 가지 않았다 | 유요시는 일본 국적자로 분류되면서 군대를 가지 않았다. | true / true | 5327 | -230 |
| `t02_en` | en | POOR ALICE | Poor Alice. | false / false | 2228 | 839 |
| `t03_ko` | ko | 한 특허법인은 전국을 돌며 쉰 다섯 건을 수임 십 사 억여원을 벌어들인 것으로 나타났다 | 한 특허법인은 전국을 돌며 쉰다섯 건을 수임 십사억여 원을 벌어들인 것으로 나타났다. | true / true | 7996 | -360 |
| `t04_en` | en | IT IS A VERY FINE OLD PLACE OF RED BRICK ... THE WINDOWS AND THE DOOR PLACE | It is a very fine old place, of red brick. softened by a pale, powdery lichen ... The windows. In the door place. | false / false | 3800 | 379 |
| `t05_ko` | ko | 지난해 삼 월 김 전 장관의 동료인 장동련 홍익대 교수가 민간 자문단장으로 위촉되면서 본격적인 공모와 개발 작업에 들어갔다 | 지난해 3월 김 전 장관의 동료인 장동연 홍익대 교수가 민간 자문단장으로 위촉되면서 본격적인 공모와 개발 작업에 들어갔다. | true / true | 10120 | -434 |
| `t06_en` | en | NOTWITHSTANDING THE HIGH RESOLUTION OF HAWKEYE HE FULLY COMPREHENDED ALL THE DIFFICULTIES AND DANGER HE WAS ABOUT TO INCUR | Notwithstanding the high resolution of Hawkeye, he fully comprehended all the difficulties and danger he was about to incur. | false / false | 8149 | 675 |
| `t07_ko` | ko | 천 구백 육십 년대 초반 우리는 남부 아프리카에서 여행하는 봉사를 수행하라는 임무를 받았습니다 | 1960년대 초반 우리는 남부 아프리카에서 여행하는 봉사를 수행하라는 임무를 받았습니다. | true / true | 7385 | -417 |
| `t08_en` | en | AND OFTEN HAS MY MOTHER SAID WHILE ON HER LAP I LAID MY HEAD SHE FEARED FOR TIME I WAS NOT MADE BUT FOR ETERNITY | And often has my mother said, while on her lap I laid my head, She feared for time I was not made, but for eternity. | false / false | 4872 | 533 |
| `t09_ko` | ko | 연구진은 남편의 경우 아내와 사이가 틀어진 후에도 충분한 수면시간이 확보된 경우라면 아내와의 결혼생활에 대해 낙관적인 자세를 유지하는 것으로 나타났다고 설명했다 | 연구진은 남편의 경우 아내와 사이가 틀어진 후에도 충분한 수면 시간이 확보된 경우라면 아내와의 결혼 생활에 대해 낙관적인 자세를 유지하는 것으로 나타났다고 설명했다. | true / true | 7048 | -438 |
| `t10_en` | en | I ALMOST THINK I CAN REMEMBER FEELING A LITTLE DIFFERENT | I almost think I can remember feeling a little different. | false / false | 3873 | 730 |

---

## 4. M4 (`v0.15.0`) 본체 설계에 바로 반영할 발견 사항

1. **OpenAI Realtime VAD & 프로토콜 규칙**:
   - 기본 VAD는 반드시 `server_vad` 사용 (`semantic_vad`는 긴 턴 병합·누락 위험).
   - VAD 활성 시 `input_audio_buffer.commit`을 수동 전송하지 않는다(빈 버퍼 `buffer too small` 오류 발생 — `840d12e`에서 실증).
   - OpenAI는 발화 종료 후 VAD 커밋 시점에 `delta` → `completed`를 빠르게 연속 방출하므로, `Phase::Open`이 짧게 지나가고 즉시 `Phase::Closed`로 확정된다. 따라서 M3 화자 분리(`SystemPcmRing` 구간 추출)에서 **`input_audio_buffer.speech_started` / `speech_stopped` 타임스탬프를 문장의 실제 발화 구간(`first_at`, `last_growth_at`)으로 매핑**해야 M3 성문 임베딩이 정확한 음성 구간을 집는다! (매우 중요 — `delta` 수신 시각은 발화 끝 시점이므로 `speech_started` 시각을 써야 함.)
2. **동일언어 번역 생략(`A3`) 규칙**:
   - OpenAI Realtime은 `language` 메타를 반환하지 않으므로 `rtt-pipeline`에 순수 텍스트 판정(`has_hangul_ko` 등 대상 언어별 스크립트 판정)을 둔다. Soniox는 네이티브 토큰 `language`가 있으면 우선 참고하되 혼합 문장(`"이번 PR에서 WASAPI fix 했어요"`)에서 한글 2음절 이상이면 한국어로 유지.
   - 만약 한 턴 안에 긴 영어 문장(예: 연속 영단어 8개+)과 한글이 함께 들어오면 번역 생략을 해제해 영어 반쪽이 번역 누락되지 않게 보호한다.
3. **보안 (`tungstenite` 헤더 trace 차단)**:
   - `W1-m4p-harness`가 확인한 대로 `tungstenite 0.26.2` `src/handshake/client.rs:183`은 `log` 로거가 `trace` 레벨일 때 `Authorization` 포함 요청 헤더를 기록한다. M4 본체의 로거 필터에서 `tungstenite` 타깃은 반드시 `info` 이상으로 제한한다.
4. **세션 수명 & 무음 비용 최적화**:
   - OpenAI Realtime은 연결당 세션 시간 제한(최대 ~30–60분) 및 무음 오디오 과금 가능성이 있으므로, M4 본체에서는 (a) 연결 끊김 시 자동 재연결, (b) 장시간 무음 구간에서 오디오 전송 억제(또는 로컬 VAD 게이팅) 여부를 스펙 단계에서 결정한다.

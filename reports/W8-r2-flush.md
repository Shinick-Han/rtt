# W8 개정 R2 보고서 — 녹음 쓰기 스레드 주기적 `BufWriter::flush`

작성일: 2026-11-25
대상 브랜치: `rtt/w8-audio` (`C:\Users\user\source\RTT\.worktrees\w8`)
병합 기준: `main` (`6a27ad7 Merge rtt/w8-audio: refuse overwriting existing part files (R1)`)
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w8\target\`

## 1. 변경 요약

프로세스가 녹음 중 강제 종료되어도 손실이 마지막 5초 이내로 제한되고, 시작 직후 42바이트 헤더만 남아 `symphonia`가 못 여는 구간을 줄이도록 쓰기 스레드에 주기적 `BufWriter::flush()`를 추가했다(`STREAMINFO` 헤더 갱신은 하지 않음).

- **`crates/rtt-audio/src/encoder.rs`**:
  - `StreamingFlacWriter`에 `encoded_blocks`/`flushed_blocks` 추적과 `has_unflushed_blocks()`, `flush()` 추가(내부 `BufWriter<File>::flush()`만 호출, `STREAMINFO` 미변경).
  - `AudioFileWriter`에 `has_unflushed_output()`(FLAC은 신규 완성 블록 기준, WAV는 신규 기록 프레임 기준) 및 `flush()` 추가.
- **`crates/rtt-audio/src/writer.rs`**:
  - `FIRST_FLUSH_DELAY_NS = 500_000_000`(500ms, 1초 이내 첫 flush)와 `PERIODIC_FLUSH_INTERVAL_NS = 5_000_000_000`(이후 5초 주기) 상수 및 `WriterSharedState::flush_count: AtomicU64` 추가.
  - `maybe_periodic_flush()`를 활성 오디오 드레인 경로와 유휴 무음 패딩 경로 양쪽에서 호출해 연속 발화·무음 루프백 모두에서 동일 주기로 `BufWriter`를 OS에 flush하도록 구현.
  - 아직 완성 프레임이 버퍼에 기록되지 않았으면(예: 저샘플레이트 초기 구간) 첫 프레임이 인코딩된 직후 flush하고 그때부터 5초 주기를 시작한다.
- **추가한 의존성**: 없음 (0건).
- **A-9 가청 시험 사용 횟수**: 이번 R2에서 0회 (누적 1/3회 유지).

## 2. 규칙 ↔ 테스트 대응표 (R2)

| 항목 | 내용 | 테스트 이름 | 결과 |
|---|---|---|---|
| R2 | 시작 1초 이내 첫 `BufWriter::flush`(500ms), 이후 5초마다 flush(`STREAMINFO` 미변경), 미마무리 상태에서 `symphonia` 열기 가능, 유휴 무음 구간에서도 5초 flush 동작 | `writer::tests::r2_periodic_flush_within_1s_then_every_5s_survives_unfinalized_open` | 통과 |

### 가짜 시계 테스트 검증 시나리오 (`r2_periodic_flush_within_1s_then_every_5s_survives_unfinalized_open`)
1. `t = 200ms`(500ms 미만): 2개 FLAC 블록 기록 후 `flush_count == 0` 확인.
2. `t = 600ms`(1초 이내): 첫 flush 발생(`flush_count == 1`), `finalize()` 없이 디스크 크기 `> 42B`, `symphonia` 열기 성공(`Ok`), `duration_ms == None`(`STREAMINFO` 미변경 확인), 디코드 샘플 `>= 4096` 확인.
3. `t = 4,600ms`(첫 flush 후 4초, 5초 미만): 추가 flush 없음(`flush_count == 1`).
4. `t = 5,700ms`(첫 flush 후 5.1초): 두 번째 flush 발생(`flush_count == 2`) 및 디스크 파일 크기 증가 확인.
5. `t = 10,800ms`(추가 5.1초 순수 무음): 유휴 틱에서도 세 번째 flush 발생(`flush_count == 3`) 및 파일 크기 증가 확인 후 정상 `stop_and_join()`·`STREAMINFO` 확정 검증.

## 3. `scripts\check.ps1` 및 정적 점검 결과

- `.\scripts\check.ps1`: **통과 (종료 코드 0, `ALL CHECKS PASSED`)**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: 전체 통과 (`rtt-audio` 단위 테스트 **25/25 통과**, `device_verify` 2건 `#[ignore]`)
- 비-테스트 코드(`crates/rtt-audio/src/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe`: **0건**.
- 실제 OpenAI 호출: **0회**. 실행 중인 `rtt.exe`/`rtt-tui.exe`/`LiveCaptions.exe` 미접촉.

## 4. 미검증 항목

- **실제 OS `TerminateProcess` 강제 종료 실측**: 가짜 시계와 녹음 도중 미마무리 파일 직접 열기로 검증했으며, 별도 자식 프로세스를 강제 종료(kill)하는 실기기 시험은 수행하지 않음(미검증).

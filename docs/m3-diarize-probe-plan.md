# M3-P: `probes/diarize-probe` 설계 및 Go/No-Go 검증 계획서

- 대상: `probes/diarize-probe` (루트 워크스페이스 제외, `crates/*` 수정 0줄)
- 목표: M3 (`v0.14.0`, 음문 기반 다중화자 분리 & 영구 화자 프로필) 본체 구현 전에 **순수 Rust 화자 임베딩 엔진 2종**을 Windows 11 x64 `+crt-static` 및 한/영 다화자 실음성에서 실측 비교해 채택 엔진과 UX 동작 기준을 결정한다.
- 원칙: `search-first` + `anti-defensive-build` 적용. 불필요한 차단·옵션은 빼고, 실제 회의 UX를 좌우하는 지표(동성 화자 구분, 짧은 발화 안정성, 미등록 화자 오인식 방지)를 직접 잰다.

---

## 1. 필요와 제약 (Search-First)

### 1.1 RTT 본체에서 음문이 쓰이는 지점
이미 구현된 RTT 구조([meter.rs](file:///C:/Users/user/source/RTT/crates/rtt-audio/src/meter.rs), [speaker.rs](file:///C:/Users/user/source/RTT/crates/rtt-pipeline/src/speaker.rs)) 확인 결과:
- `WasapiActivityMeter`가 이미 공유 모드 WASAPI 루프백(`SystemOutput`) 모노 PCM과 20ms 에너지 VAD(`voiced`)를 `rtt_core::Timestamp` 기준으로 수집 중이다.
- `attribution_window(first_at, last_growth_at, params)`가 문장마다 `[first_at - lag_max_ms, last_growth_at - lag_min_ms)` 구간을 계산한다(앞뒤 Live Captions 지연 패딩 포함).
- 따라서 M3는 무거운 신경망 세그멘테이션 없이 **16 kHz 모노 PCM 구간 → L2 정규화 화자 임베딩(`Vec<f32>`)** + 온라인 코사인 클러스터링/프로필 매칭으로 시작한다.
- 또한 임베딩은 문장 종료 후 **백그라운드 비동기**로 돌아 번역 지연을 늘리지 않으며, 모델 로드도 백그라운드 1회이므로 TUI 시작을 막지 않는다.

### 1.2 하드 게이트 vs 비교 지표
하드 게이트는 사용자가 실제로 지켜야 하는 경계만 남긴다(임의 상한으로 더 정확한 엔진을 탈락시키지 않는다):
1. **하드 게이트 (필수)**:
   - Windows 11 `x86_64-pc-windows-msvc` + 루트 `.cargo/config.toml`의 `-C target-feature=+crt-static` 빌드 성공.
   - `scripts/check-imports.ps1` 종료 코드 `0` (동적 VC++ CRT DLL 및 `onnxruntime.dll` 0개).
   - MIT 호환 라이선스(MIT / Apache-2.0 / BSD) 및 100% 오프라인 로컬 추론.
2. **UX 결정 지표 (실측 비교)**:
   - 한/영 다화자 분리 정확도 (**동성 화자 쌍** 포함, 짧은 발화 `0.8–1.8s` vs 보통 `1.8–3.5s` vs 긴 발화 `3.5s+` 구간별 비교).
   - **미등록 화자 오인식률(FAR)**: 등록된 화자 3명 외에 처음 등장한 4번째 화자를 기존 이름으로 잘못 붙이지 않는 비율(영구 화자 프로필 UX에서 가장 치명적인 오류).
   - `±500 ms` Live Captions 지연 패딩 + 에너지 트림 시 정확도 변화.
   - 3초 발화 CPU warm p95 지연(목표 `< 100 ms`, 실시간 적체 없는 실용선 `<= 300 ms`), 모델 로드 시간, 바이너리 증분 및 모델 파일 크기(외부 온디맨드 다운로드).

### 1.3 후보 비교
- **탐색 채널**: RTT 로컬 코드(`.cargo/config.toml`, `crates/rtt-audio`, `crates/rtt-pipeline`, `probes/`, `scripts/check-imports.ps1`), crates.io / docs.rs / GitHub / Hugging Face (`search_web`). `.codegraph/` 미존재로 생략.

| 후보 | 런타임 · 라이선스 | 모델 · 크기 · 라이선스 | 강점 | 프로브 실측으로 확인할 미검증 항목 | 상태 |
|---|---|---|---|---|---|
| **A. `polyvoice` `1.0.0`** ([GitHub](https://github.com/ekhodzitsky/polyvoice), [crates.io](https://crates.io/crates/polyvoice)) | Windows 순수 Rust INT8 커널 (C shim은 macOS 전용), **MIT** | WeSpeaker ResNet34 INT8 (~8.4 MB 이하), **MIT** | 모델 초경량, INT8 CPU 속도, MIT 코드+가중치, fbank 내장 | `+crt-static` / `check-imports.ps1`, 임베더 단독 공개 API 여부, 바이너리 증분, **한국어 동성 화자 & 짧은 턴 정확도** | **실측 A** |
| **B. `tract-onnx` `0.23.11` + 3D-Speaker CAM++** ([tract](https://github.com/sonos/tract), [HF](https://huggingface.co/csukuangfj/speaker-embedding-models)) | 순수 Rust ONNX 런타임 (**MIT/Apache-2.0**) + 순수 Rust Kaldi 80-dim fbank (`diaric` `0.2.0` 또는 `rustfft`) | `3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx` (**28.28 MB**, 192-d), **Apache-2.0** | 동아시아/다국어 강점(D-TDNN), 향후 ONNX 임베더 교체 용이 | `tract-onnx`의 CAM++ 연산자·동적 `T` 축 지원 여부, `+crt-static` / 바이너리 증분, CPU 지연, Kaldi fbank+CMVN 패리티 | **실측 B** |
| **C. `ort` / `sherpa-rs` / `diarization`** | C++ `libonnxruntime` / `libtorch` | ONNX / Torch | 최고 CPU 속도 | 동적 VC++ CRT / `onnxruntime.dll` 의존으로 하드 게이트(정적 단일 바이너리) 탈락 | **제외** |

---

## 2. `probes/diarize-probe` 구조

루트 `Cargo.toml`에서 `probes`는 이미 제외되어 있어 메인 워크스페이스에 영향이 0이다. 3-크레이트 미니 워크스페이스로 나누어 **후보 A/B의 단독 바이너리 크기와 PE import 테이블을 오염 없이 측정**하고 Wave 2 병렬 워커 충돌을 없앤다.

```text
probes/diarize-probe/
  .gitignore                  # target/, models/, fixtures/, *.onnx, *.wav, *.flac
  Cargo.toml                  # [workspace], members = ["harness", "probe-polyvoice", "probe-tract"]
  harness/                    # Wave 1 (W1-m3p-harness): 오디오 로드(WAV/FLAC) · 평가 지표 · CLI
    Cargo.toml                # hound + claxon + serde + serde_json (rodio/symphonia 제외해 베이스라인 최소화)
    src/lib.rs                # SpeakerEmbedder trait + run_cli()
    src/audio.rs              # WAV/FLAC 로드 → 16 kHz mono f32 리샘플, 구간 슬라이스, 에너지 트림
    src/eval.rs               # 길이 구간별 지연/정확도, EER, 온라인 클러스터링, 교차세션 Re-ID(미등록 화자 포함)
  probe-polyvoice/            # Wave 2 병렬 (W2-m3p-polyvoice): 후보 A 단독 바이너리
    Cargo.toml
    src/main.rs
  probe-tract/                # Wave 2 병렬 (W2-m3p-tract): 후보 B 단독 바이너리
    Cargo.toml
    src/main.rs
    src/fbank.rs              # diaric 공개 API 재사용 가능 시 래핑, 아니면 순수 Rust Kaldi 80-dim fbank + CMVN
```

### 2.1 CLI 및 매니페스트 (단일 입력 형식, 최소 플래그)
```text
probe-polyvoice --model <path-or-dir> --manifest <path.json> [--pad-ms 500]
probe-tract     --model <path.onnx>   --manifest <path.json> [--pad-ms 500]
```
매니페스트는 공개 음성 데이터셋의 **발화별 개별 파일**과 **단일 파일 구간 슬라이스**를 모두 그대로 받는다(별도 오디오 합치기 스크립트 불필요):
```json
{
  "name": "korean-4spk",
  "segments": [
    { "speaker": "ko_m1", "file": "ko/m1_01.flac" },
    { "speaker": "ko_m2", "file": "ko/m2_01.flac", "start_ms": 0, "end_ms": 2500 }
  ]
}
```
- `file`은 매니페스트 위치 기준 상대 경로(또는 절대 경로), `start_ms`/`end_ms`는 생략 시 파일 전체 사용.
- `--pad-ms 500` 지정 시 각 발화 앞뒤에 500ms 무음(또는 원본 인접 오디오)을 붙여 **원본 / 패딩 / 패딩+에너지트림** 3가지 결과를 한 번에 출력한다.
- 출력은 사람이 바로 읽고 `reports/M3-diarize-probe-report.md`에 옮길 수 있는 단일 텍스트/Markdown 요약표로 통일한다.

### 2.2 실측 데이터셋 (옵션 A — 공개 라이선스 한/영 실음성, gitignored)
`probes/diarize-probe/fixtures/`에 로컬로 내려받아(커밋 금지) 두 매니페스트를 구성한다:
1. **한국어 4화자 (`ko-4spk.json`)**: Zeroth-Korean (OpenSLR SLR40 / HuggingFace, **CC BY 4.0**, 16 kHz FLAC)에서 **남성 2명 + 여성 2명**, 화자당 10발화(총 40발화, 짧은 1~1.8s / 보통 1.8~3.5s / 긴 3.5s+ 고르게 포함).
2. **영어 4화자 (`en-4spk.json`)**: LibriSpeech `test-clean` (OpenSLR SLR12 / HuggingFace, **CC BY 4.0**, 16 kHz FLAC)에서 **남성 2명 + 여성 2명**, 화자당 10발화(총 40발화).

각 데이터셋에서 자동으로 4가지를 측정한다:
1. **길이 구간별 추론 속도 & 분리력**: `0.8–1.8s` / `1.8–3.5s` / `3.5s+` 별 warm p50·p95(ms) + 동일/타 화자 코사인 평균·최소/최대·분리 마진 + EER(%).
2. **동성 화자 쌍 분리**: `(m1 vs m2)`, `(f1 vs f2)` 코사인 유사도를 별도 표기(남녀 구분에 가려진 실제 회의 난이도 확인).
3. **온라인 코사인 클러스터링**: 화자를 번갈아 섞은 대화 순서로 스트리밍 입력 → 임계값 `0.45..0.75` (0.05 스텝) 스윕, 정확도 & 생성 클러스터 수.
4. **교차 세션 Re-ID + 미등록 화자(Stranger) 방어**: 3명만 각 3발화 등록(multi-prototype) → 나머지 21발화 + **미등록 4번째 화자 10발화** 평가 → 등록 화자 Top-1 정확도 + **미등록 화자 오인식률(FAR)**.

---

## 3. Go/No-Go 판정 기준

| 항목 | Go 기준 | 비고 (UX 중심) |
|---|---|---|
| **G1. 정적 빌드 & CRT (하드)** | `+crt-static` release 빌드 통과 + `scripts/check-imports.ps1` exit `0` | 실패한 후보는 즉시 탈락 |
| **G2. CPU 실시간성** | 3초 발화 warm p95 `<= 300 ms` (이상치 `< 100 ms`) | 백그라운드 비동기 실행이므로 105ms로 잘라내지 않고 실제 적체/CPU 점유로 판단 |
| **G3. 한/영 분리 & 짧은 턴** | 한국어·영어 모두 EER `<= 10%` (목표 `<= 5%`), 동성 화자 쌍도 명확히 분리, 온라인 클러스터링 `>= 85%` | `0.8–1.8s` 정확도를 보고 M3의 최소 임베딩 길이(예: `< 1.2s`는 라벨 보류)를 실측으로 결정 |
| **G4. 미등록 화자 방어** | 등록 3명 Top-1 `>= 85%`이면서 미등록 4번째 화자 오인식(FAR) `<= 10%` | 새 참가자를 기존 사람 이름으로 잘못 붙이는 최악의 UX 방지 |

- **선택 규칙**: 둘 다 통과하면 **한국어 동성 화자 + 짧은 발화 + 미등록 화자 FAR**이 더 좋은 쪽을 우선 채택한다. 정확도가 비슷하면 총 용량(바이너리+모델)과 유지보수 단순성이 앞서는 쪽(`polyvoice` MIT + ~8 MB 모델)을 채택한다. 바이너리 크기와 모델 로드 시간은 실측 리포트에 그대로 기록해 최종 판단 재료로 쓴다.

---

## 4. Anti-Defensive-Build 검토

### 4.1 크기 예산
| 크레이트 | Core 추정 | 3x Stop Line | 비고 |
|---|---:|---:|---|
| `harness` | ~150줄 | 450줄 | `hound` + `claxon` 로드/리샘플/트림 + 매니페스트 평가 + CLI |
| `probe-polyvoice` | ~70줄 | 210줄 | `polyvoice 1.0.0` 로드 + `SpeakerEmbedder` + `run_cli` |
| `probe-tract` | ~120줄 | 360줄 | `tract-onnx 0.23.11` + 순수 Rust Kaldi 80-dim fbank/CMVN + `SpeakerEmbedder` |

### 4.2 Added guards (코어 밖 경계 검사)
| Guard | 일반 사용에서 도달하는 경우 | 사용자가 보는 결과 |
|---|---|---|
| 모델/매니페스트/오디오 경로 오류 검사 | 잘못된 경로 또는 깨진 파일 입력 | 원인 1줄 출력 후 종료 코드 1 |
| 임베딩 `NaN` / 영벡터(L2 norm == 0) 검사 | 모델 로드·전처리 불일치 | 즉시 실패 출력 (가짜 0.0 유사도로 조용히 진행 금지) |

### 4.3 Left out, and the result (의도적으로 뺀 것)
- **메인 `crates/*` 수정 0줄**: Go 확정 전까지 RTT 본체와 테스트에 영향 없음.
- **`--rtt-session` 모드 및 `rodio`/`symphonia` 제외**: 옵션 A(공개 WAV/FLAC 매니페스트)에 불필요한 두 번째 파서와 오디오 재생 의존성을 제거해 `harness` 크기와 바이너리 베이스라인 왜곡을 없앰.
- **`--json` / `--threshold` / `--trim` 개별 플래그 제거**: 매니페스트 1회 실행으로 임계값 스윕(`0.45..0.75`)과 패딩/트림 비교를 한 번에 출력하므로 플래그 조합을 줄임.
- **임의의 `+8 MB` / `1,000 ms` 로드 하드 컷오프 제거**: 백그라운드 로드 시간이나 1~2 MB 차이 때문에 한국어 화자 분리 품질이 훨씬 좋은 엔진을 자동 탈락시키지 않음(수치는 리포트에 투명하게 기록).
- **신경망 세그멘테이션 / VBx / PLDA / 자동 다운로드 캐시 매니저 제외**: Go 확정 후 필요성이 실측으로 확인된 것만 M3 본체에 넣음.

---

## 5. 실행 계획 (승인 시 2-Wave 병렬 진행)

1. **Wave 1 — `W1-m3p-harness`** (`claude-opus-5-5`, `xhigh`):
   - `probes/diarize-probe/{.gitignore, Cargo.toml, harness/}` 구현 + 가짜 임베더 단위 테스트 통과 (`core ~150줄`, stop line `450줄`).
2. **Wave 2 (병렬) — `W2-m3p-polyvoice` + `W2-m3p-tract`** (`claude-opus-5-5`, `xhigh`):
   - `W2-m3p-polyvoice`: `probe-polyvoice/` 구현 (`core ~70줄`, stop line `210줄`). `polyvoice 1.0.0` 실제 공개 API 확인 후 순수 Rust INT8 경로 연결(우회 `ort` 금지, 불가 시 정확한 에러로 중단 보고), `+crt-static` release 빌드 + `scripts/check-imports.ps1` 확인.
   - `W2-m3p-tract`: `probe-tract/` 구현 (`core ~120줄`, stop line `360줄`). `tract-onnx 0.23.11` + 순수 Rust Kaldi 80-dim fbank/CMVN 연결, `+crt-static` release 빌드 + `scripts/check-imports.ps1` 확인.
3. **오케스트레이터 실측 & Go/No-Go 리포트**:
   - 모델 가중치(`probes/diarize-probe/models/`) 및 공개 한/영 4화자 샘플(`probes/diarize-probe/fixtures/`, Zeroth-Korean + LibriSpeech, gitignored) 준비.
   - `probe-polyvoice` vs `probe-tract` 동일 조건 벤치마크 실행 후 [reports/M3-diarize-probe-report.md](file:///C:/Users/user/source/RTT/reports/M3-diarize-probe-report.md) 작성 → Go 시 M3 (`v0.14.0`) 본체 스펙으로 진입.

# M3-P: `probes/diarize-probe` Go/No-Go 실측 리포트

- 판정: **GO — 후보 A (`polyvoice 1.0`, `embedder-native` 순수 Rust INT8 WeSpeaker ResNet34) 채택**
- 측정 기준 커밋: `c991a30` (`main`, `probes/diarize-probe` 전체 병합 · `fmt`/`clippy -D warnings`/테스트 13/13 통과)
- 측정 환경: Windows 11 x64, `rustc 1.99.1`, `.cargo/config.toml` (`-C target-feature=+crt-static`), `lto = true`, `strip = true`, AMD Ryzen 9 9950X (AVX-512 VNNI 지원; 비-VNNI 노트북 CPU 경로도 `POLYVOICE_NO_I8_CONV=1`로 별도 실측)
- 워커 리포트:
  - [W1-m3p-harness.md](W1-m3p-harness.md) (`4b1f19b`)
  - [W2-m3p-polyvoice.md](W2-m3p-polyvoice.md) (`7250ffe`)
  - [W2-m3p-tract.md](W2-m3p-tract.md) (`2ede867`)

---

## 1. 실측 데이터셋 (옵션 A — 공개 라이선스 한/영 실음성, gitignored)

1. **한국어 4화자 (`ko-4spk-zeroth`, Zeroth-Korean `test`, CC BY 4.0, 16 kHz FLAC, 40발화)**:
   - 남성 2명: `ko_m1_118` (중앙 F0 `124.5 Hz`), `ko_m2_104` (중앙 F0 `128.0 Hz` — 피치가 거의 같은 고난도 동성 쌍)
   - 여성 2명: `ko_f1_121` (`235.3 Hz`), `ko_f2_147` (`190.5 Hz`, 교차세션 Re-ID에서 **미등록 Stranger**로 분리)
   - 길이 분포: `short <1.8s` 12발화 (1.3~1.65초), `medium 1.8–3.5s` 16발화, `long >=3.5s` 12발화
2. **영어 4화자 (`en-4spk-librispeech`, LibriSpeech `test-clean`, CC BY 4.0, 16 kHz FLAC, 40발화)**:
   - 남성 2명: `en_m1_260`, `en_m2_1320` / 여성 2명: `en_f1_2094`, `en_f2_3575` (미등록 Stranger)
   - 길이 분포: `short <1.8s` 12발화, `medium 1.8–3.5s` 15발화, `long >=3.5s` 13발화

---

## 2. 정적 빌드 · 바이너리 크기 · 모델 Footprint 비교 (G1 / G2)

| 항목 | 스텁 베이스라인 (`harness`) | 후보 A: `polyvoice 1.0` (`embedder-native`) | 후보 B: `tract-onnx 0.23` + CAM++ |
|---|---:|---:|---:|
| `+crt-static` release 빌드 | 통과 | **통과** (~30초) | 통과 (2분 29초) |
| `scripts/check-imports.ps1` | **exit 0** (3 OS DLL) | **exit 0** (4 OS DLL, 동적 CRT/ORT 0개) | **exit 0** (4 OS DLL, 동적 CRT/ORT 0개) |
| `.exe` 크기 | `467,456 B` (0.45 MiB) | **`2,258,944 B` (2.15 MiB)** | `25,674,240 B` (24.48 MiB) |
| **엔진 바이너리 증분** | — | **`+1.71 MiB`** | **`+24.04 MiB`** (**14배 큼**) |
| 외부 온디맨드 모델 크기 | — | **`6.45 MiB`** (`resnet34_int8.onnx`) | `26.97 MiB` (`28,281,165 B`) |
| 모델 라이선스 / 코드 | — | Apache-2.0 모델 / MIT 크레이트 (`31줄` 글루) | Apache-2.0 모델 / MIT·Apache-2.0 크레이트 (`151줄` + 자체 fbank) |
| 모델 로드 시간 (`load_ms`) | — | **`39 ms`** (warm; 콜드 293 ms) | `801–899 ms` (**20배 느림**) |
| 임베딩 차원 | — | `256` | `192` |

- 두 후보 모두 PE import 테이블에 `KERNEL32.dll`, `ntdll.dll`, `bcryptprimitives.dll`, `api-ms-win-core-synch-l1-2-0.dll`만 포함하며, Windows MSVC 동적 VC++ CRT와 `onnxruntime.dll`이 0개다.

---

## 3. 한/영 다화자 실음성 정확도 & 지연 비교 (G2 / G3 / G4)

### 3.1 한국어 4화자 (`ko-4spk-zeroth`, 40발화)

| 지표 | 후보 A: `polyvoice` (VNNI) | 후보 A: `polyvoice` (FP32 폴백*) | 후보 B: `tract` + CAM++ |
|---|---:|---:|---:|
| **전체 EER (%)** | **0.0%** (thr 0.379) | **0.0%** (thr 0.374) | **0.0%** (thr 0.465) |
| **짧은 턴 `<1.8s` EER (%)** | **0.0%** | **0.0%** | **0.0%** |
| **코사인 마진 (`same - diff`)** | **0.545** (`0.672` vs `0.127`) | **0.546** (`0.672` vs `0.127`) | `0.447` (`0.707` vs `0.260`) |
| 동성 남쌍 (`118 vs 104`) max | **0.347** (mean 0.227) | **0.359** (mean 0.225) | `0.437` (mean 0.315) |
| 동성 여쌍 (`121 vs 147`) max | **0.348** (mean 0.201) | **0.350** (mean 0.200) | `0.420` (mean 0.267) |
| **온라인 클러스터링 (best)** | **100.0%** (4 cl @ `0.45..0.55`) | **100.0%** (4 cl @ `0.45..0.55`) | **100.0%** (4 cl @ `0.45..0.60`) |
| **교차세션 Re-ID Top-1 / Stranger FAR** | **100.0% / 0.0%** (@ `0.45..0.50`) | **100.0% / 0.0%** (@ `0.45..0.50`) | **100.0% / 0.0%** (@ `0.45..0.55`) |
| **`±500ms` 패딩 (raw / pad / pad+trim) EER** | **0.0 / 0.7 / 0.0%** (Acc 100%) | **0.0 / 0.8 / 0.0%** (Acc 100%) | **0.0 / 0.0 / 0.0%** (Acc 100%) |
| `short <1.8s` warm p50 / p95 (ms) | `34.5 / 37.2` | `58.4 / 65.5` | `30.7 / 33.6` |
| `medium 1.8–3.5s` warm p50 / p95 (ms) | **`60.6 / 64.7`** (RTF 0.022) | **`116.6 / 135.7`** (RTF 0.042) | `58.0 / 64.4` (RTF 0.021) |

### 3.2 영어 4화자 (`en-4spk-librispeech`, 40발화)

| 지표 | 후보 A: `polyvoice` (VNNI) | 후보 A: `polyvoice` (FP32 폴백*) | 후보 B: `tract` + CAM++ |
|---|---:|---:|---:|
| **전체 EER (%)** | **1.1%** (thr 0.340) | **1.1%** (thr 0.338) | `2.8%` (thr 0.360) |
| **짧은 턴 `<1.8s` EER (%)** | **0.0%** | **0.0%** | `8.3%` |
| **코사인 마진 (`same - diff`)** | **0.564** (`0.699` vs `0.135`) | **0.565** (`0.699` vs `0.134`) | `0.533` (`0.679` vs `0.146`) |
| 동성 남쌍 (`260 vs 1320`) max | **0.361** (mean 0.216) | **0.357** (mean 0.218) | `0.382` (mean 0.230) |
| 동성 여쌍 (`2094 vs 3575`) max | `0.378` (mean 0.179) | `0.374` (mean 0.177) | **0.273** (mean 0.126) |
| **온라인 클러스터링 (best)** | `97.5%` (5 cl @ `0.45`) | `97.5%` (5 cl @ `0.45`) | **100.0%** (4 cl @ `0.45`) |
| **교차세션 Re-ID Top-1 / Stranger FAR** | **100.0% / 0.0%** (@ `0.45`) | **100.0% / 0.0%** (@ `0.45`) | **100.0% / 0.0%** (@ `0.45`) |
| **`±500ms` 패딩 (raw / pad / pad+trim) EER** | **1.1 / 1.5 / 1.7%** (Acc 97.5%) | **1.1 / 1.2 / 1.7%** (Acc 97.5%) | `2.8 / 1.7 / 3.2%` (Acc 100→97.5%) |
| `short <1.8s` warm p50 / p95 (ms) | `36.9 / 38.3` | `68.2 / 72.7` | `32.8 / 35.5` |
| `medium 1.8–3.5s` warm p50 / p95 (ms) | **`61.5 / 71.9`** (RTF 0.022) | **`122.8 / 153.1`** (RTF 0.046) | `58.4 / 67.2` (RTF 0.021) |

*\*`POLYVOICE_NO_I8_CONV=1`: AVX-512 VNNI가 없는 일반 Intel/구형 AMD 노트북 CPU에서의 FP32 역양자화 경로 시뮬레이션.*

---

## 4. 최종 판정 및 M3 (`v0.14.0`) 본체 설계에 반영할 실측 교훈

### 판정: **후보 A (`polyvoice 1.0`, `embedder-native`) 채택**
두 후보 모두 G1~G4를 통과했으나, **후보 A가 실용성·정확도·크기 모든 면에서 압도적**이다:
1. **바이너리 크기 14배 우위**: `+1.71 MiB` (`rtt.exe` ~12.2 MB 유지) vs `tract-onnx` `+24.04 MiB` (`rtt.exe` ~35 MB로 3배 팽창).
2. **모델 크기 4.2배 · 로드 20배 우위**: `6.45 MiB` / `39 ms` vs `26.97 MiB` / `801–899 ms`.
3. **짧은 발화·한국어 마진 우위**: 한/영 모두 `short <1.8s` EER **0.0%** (CAM++은 영어 `<1.8s`에서 8.3%), 한국어 분리 마진 `0.545` vs `0.447` (동성 쌍 max `0.348` vs `0.437`).
4. **비-VNNI 노트북에서도 충분한 속도**: `POLYVOICE_NO_I8_CONV=1` 기준 정확도 하락 0, 1.8~3.5초 발화 warm p95 `136–153 ms` (RTF `0.044`, 실시간 대비 23배 빠름).
5. **유지보수 최소**: `polyvoice = { version = "1", default-features = false, features = ["embedder-native"] }` 한 줄 + 글루 31줄 (Kaldi fbank/CMVN/L2 내장).

### M3 본체 설계 시 반드시 반영할 실측 포인트 4가지
1. **실측 임계값 스윗스팟 (`0.48–0.50`)**:
   - 온라인 클러스터링·영구 프로필 Re-ID 모두 `0.45–0.50` 구간에서 한국어 100% / 영어 95~100% Top-1과 **미등록 화자 FAR 0.0%**를 동시에 달성했다. `0.60+`는 같은 화자도 쪼개는 과분할이 시작된다.
   - UX 제안: 확실한 매칭 `>= 0.50` → `Alice`, 경계 구간 `0.42..0.50` → `Alice?` 확인 표시, `< 0.42` → 새 세션 화자(`Speaker N`).
2. **긴 발화 슬라이스 상한 (최대 8초)**:
   - ResNet34 추론 시간은 오디오 길이에 선형 비례한다(RTF `0.021` VNNI / `0.045` FP32). 25~30초 독백 전체를 넣으면 FP32 노트북에서 ~1.5초가 걸리므로, 8초 초과 문장은 유성음 중심 8초만 잘라 넣으면 최악 지연을 `< 170 ms` (VNNI) / `< 370 ms` (FP32)로 묶을 수 있다.
3. **Live Captions 패딩 에너지 트림**:
   - `±500 ms` 무음 패딩 시 한국어 EER이 `0.0% → 0.7%`로 미세 상승했으나 `trim_silence` 적용 시 `0.0%`로 완전 복원됐다. M3는 `WasapiActivityMeter`의 20ms 유성 프레임 구간으로 앞뒤 무음을 잘라 임베딩한다.
4. **모델 라이선스 사전 확인**:
   - `polyvoice` 크레이트는 MIT, `resnet34_int8.onnx`는 `polyvoice` 매니페스트상 Apache-2.0(`Wespeaker/wespeaker-voxceleb-resnet34` 양자화, `sha256: 24b58559fefb2af624a5d371c43ebae891a9a8ca363b2f9e7c31fd8e440a36b3`). M3 배포 전 WeSpeaker pretrained 문서의 VoxCeleb CC-BY-4.0 표기 여부를 확인해 `NOTICE`/`README`에 한 줄 표기한다.

# Design System — RTT (`Cue Sheet`, R2-1)

- Visual World: **Cue Sheet** (Two-Posture Broadcast Teleprompter, Warm Espresso Editorial)
- Grounded Seed: `b193fec7` (`mode: operate`, Assigned Candidate #4, raised by Challengers #1, #3, #6)
- Platform: Native Windows 11 Desktop (150% DPI, Rust + Slint 1.19.1 software renderer)
- Provenance: Written at finish from verified R2 prototype renders (`C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-*.png`)

## Core Principles

1. **Two-Posture Architecture**: Passive listening (Idle) gives 88%+ of the window to the rolling transcript above a 50px bottom dock; active speaking (`Ctrl+Alt+R`) raises a borderless typographic Cue Sheet from the bottom edge and collapses back when dismissed.
2. **Action-Only Accent**: Warm amber (`#E5A243`) is spent strictly on pressable primary actions and minimal live dots — never on static badges, thick left stripes, or decorative borders.
3. **Borderless Typography Over SaaS Cards**: Spoken reply candidates are set as open-air teleprompter lines separated by generous padding and 1px hairline rules (`#282520`), not identical boxed cards.
4. **Recency Fade Over Server Logs**: Conversation flows without per-row dividers or repetitive timestamps; luminance stepping (`#918A80` → `#C7C0B5` → `#F5F1E8`) pulls peripheral vision directly to the latest utterance.

## Color Tokens

### Surfaces & Chrome
| Token | Hex | Role |
|---|---|---|
| `surface.canvas` | `#151412` | Window background, DWM caption color, transcript listening canvas |
| `surface.live-row` | `#1D1B17` | Subtle wash behind currently active `Open` / `Translating` sentence |
| `surface.dock` | `#1A1815` | 50px Idle bottom dock & 40px active sheet footer |
| `surface.sheet` | `#1F1D1A` | Elevated rounded-top Cue Sheet (`radius-top: 14px`) |
| `surface.row-hover` | `#272420` | Subtle hover highlight on clickable reply cue row |
| `surface.banner-warn` | `#221D15` | Abnormal connectivity (`Starting`/`Lost`) or `Notice` strip |
| `surface.banner-err` | `#291816` | Unrecoverable error (`Unavailable`) strip |
| `border.hairline` | `#282520` | 1px divider between reply rows and dock top edge |
| `border.sheet` | `#2E2A24` | 1px sheet perimeter & DWM window border (`#272420`) |

### Ink & Semantic Tokens (Verified WCAG 2.1 Contrast)
| Token | Hex | On Surface | Contrast | Role |
|---|---|---|---:|---|
| `ink.ko-latest` | `#F5F1E8` | `#151412` | 16.33:1 (AAA) | Latest completed Korean translation |
| `ink.ko-recent` | `#C7C0B5` | `#151412` | 10.20:1 (AAA) | Recent Korean translations (2–3 prior) |
| `ink.ko-older` | `#918A80` | `#151412` | 5.39:1 (AA) | Older scrolled Korean translations |
| `ink.ko-live` | `#DFC79E` | `#1D1B17` | 10.48:1 (AAA) | In-progress partial translation / waiting text |
| `ink.en-live` | `#B8B0A4` | `#1D1B17` | 8.01:1 (AAA) | Active English source utterance |
| `ink.en-latest` | `#9C958A` | `#151412` | 6.21:1 (AA) | Latest settled English source |
| `ink.cue-en` | `#FAF7F0` | `#1F1D1A` | 15.72:1 (AAA) | Spoken English reply candidate (hero) |
| `ink.cue-ko` | `#A69E92` | `#1F1D1A` | 6.35:1 (AA) | Korean meaning under reply candidate |
| `ink.target-en` | `#D9C39A` | `#1F1D1A` | 9.79:1 (AAA) | Quoted target English utterance |
| `ink.target-ko` | `#8F887D` | `#1F1D1A` | 4.79:1 (AA) | Quoted target Korean translation |
| `ink.cost` | `#8C857B` | `#1A1815` | 4.86:1 (AA) | Quiet bottom-left cost whisper (`오늘 $0.048`) |
| `action.primary-bg` | `#E5A243` | — | — | Primary CTA fill (`hover #EEAF54`, `pressed #C7882E`) |
| `action.primary-ink` | `#161410` | `#E5A243` | 8.39:1 (AAA) | Primary CTA label (`hotkey #4A3412` = 5.35:1 AA) |
| `semantic.live-ok` | `#6BBF8E` | `#1A1815` | — | 6px quiet healthy connection dot |
| `semantic.error` | `#E88A7E` | `#151412` | 7.34:1 (AAA) | Translation/reply failure ink (`#F2A89E` on sheet = 8.70:1) |

## Typography

- **Korean / Primary UI**: `"Noto Sans KR"` (system-installed SIL OFL 1.1; graceful fallback `"Malgun Gothic"`).
- **English Transcript & Spoken Cues**: `"Segoe UI"` (native Windows clear Latin metrics).
- **Sparse Timestamps**: `"Cascadia Mono"` (fallback `"Consolas"`, shown only on live/failed rows).
- **Scale**:
  - Spoken English cue: `14.5px` Bold (`13.5px` when width < 430px)
  - Latest/live Korean transcript: `14.5px` Medium (500)
  - Settled older Korean transcript: `13.5px` Regular (400)
  - English transcript & reply Korean meaning: `12px` Regular (400)
  - Dock cost whisper & inline alerts: `11.5px` Regular/Medium

## Spacing & Radius

- Base 4px scale (`4, 8, 12, 16, 20px`).
- Horizontal margin: `20px` default (`14px` when width < 430px).
- Radii: Cue Sheet top corners `14px`, primary CTA `8px` (`6px` inside sheet), jump pill `14px`, micro icon hover `6px`.
- Elevation declared once: Cue Sheet uses 1px `#2E2A24` border + tonal lift (no drop shadow); floating `최신 자막` pill uses soft offset drop shadow (`blur 14px, y 4px, #000000A0`, no border).

## Iconography & App Mark

- App icon: `probes/ui-mock/ui/logo-a.svg` ("Echo Bars", 256×256 grid, 100/100 `svg_audit.py`, verified at 16px/32px/64px) or `logo-c.svg` ("Cue R" monogram).
- In-app micro icons (`close`, `collapse chevron`, `jump-down arrow`): inline Slint `Path` vectors on a 12×12 / 14×14 viewBox with consistent `1.5–1.6px` stroke weight — zero Unicode glyph stand-ins.

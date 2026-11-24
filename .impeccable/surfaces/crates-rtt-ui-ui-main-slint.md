---
version: 1
slug: "crates-rtt-ui-ui-main-slint"
primary_target: "crates/rtt-ui/ui/main.slint"
related_targets: []
---

# Surface Brief: RTT Main Sidekick Window

- Target: crates/rtt-ui/ui/main.slint
- Mode: Operate (with peripheral Read posture)
- Audience & Job: Single user watching English Discord streams at 150% DPI; glances sideways to follow Korean translations and presses Ctrl+Alt+R to speak one of 3 English reply candidates aloud.
- Constraints: Slint 1.19.1 software renderer, Working Set <= 60 MB, CPU <= 3% of 1 core (<= 0.5% minimized), title="RTT", min 360x300, default 520x620, no system font installation.

## Direction contract

THESIS: Replace the perpetual 50:50 SaaS-card dashboard with a two-posture broadcast teleprompter (Cue Sheet) where passive listening owns 88% of the window and active speaking raises a borderless typographic cue sheet on demand.
OWN-WORLD: Warm espresso dark canvas (#151412), elevated rounded sheet (#1F1D1A), Noto Sans KR editorial typography with recency fade, single action-only amber (#E5A243) strictly on the pressable trigger, zero boxed cards, zero colored left stripes, zero DevOps telemetry footer.
STORY: User glides eyes over receding past lines to the luminous current Korean line, presses Ctrl+Alt+R without losing Discord focus, reads one bold English line aloud in 0.5s, and dismisses the sheet back to calm listening.
FIRST VIEWPORT: Idle opens with full-bleed warm transcript stream and a single 52px bottom dock (quiet daily cost + amber trigger); Active raises a 14px-rounded top-edge Cue Sheet holding target context and 3 unboxed hairline-separated spoken lines.
FORM: Grounded candidate #4 (Stage Cue Sheet & Folding Wing), seed key b193fec7 (mode: operate), raised by Challenger #1 (in-place live spotlight), Challenger #3 (action-only accent), and Challenger #6 (luminance/hairline state without rainbow pills).
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

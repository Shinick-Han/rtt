//! Pure speaker-attribution logic (SP-2, SP-3, SP-4) and runtime dependency bundle (SP-1, RT-2).

use std::sync::Arc;

use rtt_core::{Speaker, Timestamp};
use rtt_session_core::{Activity, ActivityMeter, MicCaptionsSwitch, SpeakerParams};

/// Optional speaker-attribution dependencies attached to [`crate::PipelineEngine`].
#[derive(Clone)]
pub struct SpeakerAttribution {
    /// Continuous voice-activity meter for system output and microphone.
    pub meter: Arc<dyn ActivityMeter>,
    /// Window and dominance tuning parameters.
    pub params: SpeakerParams,
    /// Shared Live Captions microphone option switch.
    pub mic_switch: Arc<MicCaptionsSwitch>,
}

/// Computes the half-open attribution window `[first_at - lag_max_ms, last_growth_at - lag_min_ms)`
/// per SP-2 and SP-3.
///
/// Returns `Some((from, to, window_ms))` when `to > from`, or `None` when the window is empty.
#[must_use]
pub fn attribution_window(
    first_at: Timestamp,
    last_growth_at: Timestamp,
    params: &SpeakerParams,
) -> Option<(Timestamp, Timestamp, u64)> {
    let lag_max = i64::try_from(params.lag_max_ms).unwrap_or(i64::MAX);
    let lag_min = i64::try_from(params.lag_min_ms).unwrap_or(i64::MAX);
    let from = first_at.add_ms(lag_max.saturating_neg());
    let to = last_growth_at.add_ms(lag_min.saturating_neg());
    if to.as_millis() <= from.as_millis() {
        return None;
    }
    let window_ms = to.saturating_elapsed_ms(from);
    Some((from, to, window_ms))
}

/// Pure speaker decision function implementing SP-4, also reused by `probes/mic-drill-analyze`.
///
/// Rules evaluated in order:
/// 1. If either side's `covered_ms` is less than 50% of `window_ms` (or `window_ms == 0`) -> [`Speaker::Unknown`].
/// 2. If `m.voiced_ms >= params.min_voiced_ms` and `m.voiced_ms >= params.dominance * s.voiced_ms` -> [`Speaker::Me`].
/// 3. If `s.voiced_ms >= params.min_voiced_ms` and `s.voiced_ms >= params.dominance * m.voiced_ms` -> [`Speaker::Them`].
/// 4. Otherwise -> [`Speaker::Unknown`].
#[must_use]
pub fn judge(window_ms: u64, s: Activity, m: Activity, params: &SpeakerParams) -> Speaker {
    if window_ms == 0 {
        return Speaker::Unknown;
    }

    // Rule 1: both sources must cover at least 50% of the window.
    if s.covered_ms.saturating_mul(2) < window_ms || m.covered_ms.saturating_mul(2) < window_ms {
        return Speaker::Unknown;
    }

    let dominance = f64::from(params.dominance);
    let s_voiced = s.voiced_ms as f64;
    let m_voiced = m.voiced_ms as f64;

    // Rule 2: Me wins when voiced >= min_voiced_ms and dominates system output.
    if m.voiced_ms >= params.min_voiced_ms && m_voiced >= dominance * s_voiced {
        return Speaker::Me;
    }

    // Rule 3: Them wins when voiced >= min_voiced_ms and dominates microphone.
    if s.voiced_ms >= params.min_voiced_ms && s_voiced >= dominance * m_voiced {
        return Speaker::Them;
    }

    // Rule 4: Ambiguous / silent / overlap -> Unknown.
    Speaker::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sp3_attribution_window_calculation_and_empty_guard() {
        let params = SpeakerParams {
            lag_min_ms: 300,
            lag_max_ms: 1_800,
            ..SpeakerParams::default()
        };
        let t0 = Timestamp::from_millis(10_000);
        let t1 = Timestamp::from_millis(10_500);

        let (from, to, len) = attribution_window(t0, t1, &params).expect("non-empty window");
        assert_eq!(from, Timestamp::from_millis(8_200));
        assert_eq!(to, Timestamp::from_millis(10_200));
        assert_eq!(len, 2_000);

        // Inverted lag_min >= lag_max with equal timestamps yields None.
        let bad = SpeakerParams {
            lag_min_ms: 1_800,
            lag_max_ms: 1_800,
            ..SpeakerParams::default()
        };
        assert!(attribution_window(t0, t0, &bad).is_none());
    }

    #[test]
    fn sp4_judge_coverage_dominance_and_min_voiced_boundaries() {
        let params = SpeakerParams {
            min_voiced_ms: 300,
            dominance: 2.0,
            ..SpeakerParams::default()
        };
        let full = |voiced_ms| Activity {
            voiced_ms,
            covered_ms: 1_000,
        };

        // Window 0 -> Unknown.
        assert_eq!(judge(0, full(500), full(0), &params), Speaker::Unknown);

        // Coverage < 50% on either side -> Unknown.
        assert_eq!(
            judge(
                1_000,
                Activity {
                    voiced_ms: 400,
                    covered_ms: 499
                },
                full(0),
                &params
            ),
            Speaker::Unknown
        );
        assert_eq!(
            judge(
                1_000,
                full(0),
                Activity {
                    voiced_ms: 400,
                    covered_ms: 499
                },
                &params
            ),
            Speaker::Unknown
        );
        // Exactly 50% coverage passes Rule 1.
        assert_eq!(
            judge(
                1_000,
                Activity {
                    voiced_ms: 0,
                    covered_ms: 500
                },
                Activity {
                    voiced_ms: 300,
                    covered_ms: 500
                },
                &params
            ),
            Speaker::Me
        );

        // Below min_voiced_ms -> Unknown.
        assert_eq!(judge(1_000, full(0), full(299), &params), Speaker::Unknown);
        assert_eq!(judge(1_000, full(299), full(0), &params), Speaker::Unknown);

        // Exact dominance boundary (2.0x): 600 vs 300 wins; 599 vs 300 is Unknown.
        assert_eq!(judge(1_000, full(300), full(600), &params), Speaker::Me);
        assert_eq!(
            judge(1_000, full(300), full(599), &params),
            Speaker::Unknown
        );
        assert_eq!(judge(1_000, full(600), full(300), &params), Speaker::Them);
        assert_eq!(
            judge(1_000, full(599), full(300), &params),
            Speaker::Unknown
        );
    }
}

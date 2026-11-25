//! Real-time safe sample format conversion and channel downmix/upmix (A-2, A-4).

/// Converts a normalized `f32` sample in `-1.0..=1.0` to signed 16-bit PCM.
#[inline]
#[must_use]
pub fn f32_to_i16(sample: f32) -> i16 {
    if !sample.is_finite() {
        return 0;
    }
    let clamped = sample.clamp(-1.0, 1.0);
    if clamped <= -1.0 {
        i16::MIN
    } else if clamped >= 1.0 {
        i16::MAX
    } else {
        (clamped * f32::from(i16::MAX)).round() as i16
    }
}

/// Converts a normalized `f64` sample in `-1.0..=1.0` to signed 16-bit PCM.
#[inline]
#[must_use]
pub fn f64_to_i16(sample: f64) -> i16 {
    if !sample.is_finite() {
        return 0;
    }
    let clamped = sample.clamp(-1.0, 1.0);
    if clamped <= -1.0 {
        i16::MIN
    } else if clamped >= 1.0 {
        i16::MAX
    } else {
        (clamped * f64::from(i16::MAX)).round() as i16
    }
}

/// Converts a signed 32-bit PCM sample to signed 16-bit PCM.
#[inline]
#[must_use]
pub const fn i32_to_i16(sample: i32) -> i16 {
    (sample >> 16) as i16
}

/// Converts an unsigned 16-bit PCM sample to signed 16-bit PCM.
#[inline]
#[must_use]
pub const fn u16_to_i16(sample: u16) -> i16 {
    (sample as i32 - 32768) as i16
}

/// Converts an unsigned 8-bit PCM sample to signed 16-bit PCM.
#[inline]
#[must_use]
pub const fn u8_to_i16(sample: u8) -> i16 {
    ((sample as i32 - 128) << 8) as i16
}

/// Converts a single interleaved `f32` input frame into `out_channels` (1 or 2) `i16` samples.
///
/// For `out_channels == 1`, all input channels are averaged (A-2).
/// For `out_channels == 2`, mono input is duplicated and multi-channel input uses channels 0 and 1.
/// Returns the number of samples written to `out` (always `out_channels` when valid, else 0).
#[inline]
pub fn convert_frame_f32(frame: &[f32], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0.0f32;
            for &s in frame {
                if s.is_finite() {
                    sum += s;
                }
            }
            out[0] = f32_to_i16(sum / frame.len() as f32);
            1
        }
        2 => {
            let left = f32_to_i16(frame[0]);
            let right = frame.get(1).copied().map_or(left, f32_to_i16);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

/// Converts a single interleaved `i16` input frame into `out_channels` (1 or 2) `i16` samples.
#[inline]
pub fn convert_frame_i16(frame: &[i16], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0i64;
            for &s in frame {
                sum += i64::from(s);
            }
            let avg = sum / (frame.len() as i64);
            out[0] = avg.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
            1
        }
        2 => {
            let left = frame[0];
            let right = frame.get(1).copied().unwrap_or(left);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

/// Converts a single interleaved `i32` input frame into `out_channels` (1 or 2) `i16` samples.
#[inline]
pub fn convert_frame_i32(frame: &[i32], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0i64;
            for &s in frame {
                sum += i64::from(i32_to_i16(s));
            }
            let avg = sum / (frame.len() as i64);
            out[0] = avg.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
            1
        }
        2 => {
            let left = i32_to_i16(frame[0]);
            let right = frame.get(1).copied().map_or(left, i32_to_i16);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

/// Converts a single interleaved `u16` input frame into `out_channels` (1 or 2) `i16` samples.
#[inline]
pub fn convert_frame_u16(frame: &[u16], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0i64;
            for &s in frame {
                sum += i64::from(u16_to_i16(s));
            }
            let avg = sum / (frame.len() as i64);
            out[0] = avg.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
            1
        }
        2 => {
            let left = u16_to_i16(frame[0]);
            let right = frame.get(1).copied().map_or(left, u16_to_i16);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

/// Converts a single interleaved `f64` input frame into `out_channels` (1 or 2) `i16` samples.
#[inline]
pub fn convert_frame_f64(frame: &[f64], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0.0f64;
            for &s in frame {
                if s.is_finite() {
                    sum += s;
                }
            }
            out[0] = f64_to_i16(sum / frame.len() as f64);
            1
        }
        2 => {
            let left = f64_to_i16(frame[0]);
            let right = frame.get(1).copied().map_or(left, f64_to_i16);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

/// Converts a single interleaved `u8` input frame into `out_channels` (1 or 2) `i16` samples.
#[inline]
pub fn convert_frame_u8(frame: &[u8], out_channels: u16, out: &mut [i16; 2]) -> usize {
    if frame.is_empty() {
        return 0;
    }
    match out_channels {
        1 => {
            let mut sum = 0i64;
            for &s in frame {
                sum += i64::from(u8_to_i16(s));
            }
            let avg = sum / (frame.len() as i64);
            out[0] = avg.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
            1
        }
        2 => {
            let left = u8_to_i16(frame[0]);
            let right = frame.get(1).copied().map_or(left, u8_to_i16);
            out[0] = left;
            out[1] = right;
            2
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a2_downmix_stereo_to_mono_averages_channels() {
        let mut out = [0i16; 2];
        let written = convert_frame_f32(&[0.5, -0.5], 1, &mut out);
        assert_eq!(written, 1);
        assert_eq!(out[0], 0);

        let written = convert_frame_f32(&[1.0, 0.0], 1, &mut out);
        assert_eq!(written, 1);
        assert!((i32::from(out[0]) - 16384).abs() <= 1);

        let written = convert_frame_i16(&[10_000, 20_000], 1, &mut out);
        assert_eq!(written, 1);
        assert_eq!(out[0], 15_000);
    }

    #[test]
    fn a2_stereo_and_mono_upmix_preserve_channels() {
        let mut out = [0i16; 2];
        assert_eq!(convert_frame_i16(&[1234], 2, &mut out), 2);
        assert_eq!(out, [1234, 1234]);

        assert_eq!(convert_frame_i16(&[100, -200, 999], 2, &mut out), 2);
        assert_eq!(out, [100, -200]);
    }

    #[test]
    fn a2_f32_clamps_extremes_and_non_finite() {
        assert_eq!(f32_to_i16(2.5), i16::MAX);
        assert_eq!(f32_to_i16(-2.5), i16::MIN);
        assert_eq!(f32_to_i16(f32::NAN), 0);
        assert_eq!(f32_to_i16(f32::INFINITY), 0);
    }
}

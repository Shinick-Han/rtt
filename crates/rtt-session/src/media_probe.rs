//! Lightweight pure-Rust WAV and FLAC header probing for S-8 crash recovery.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Basic audio stream metadata extracted from a WAV or FLAC header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbedAudio {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels.
    pub channels: u16,
    /// Estimated or exact duration in milliseconds.
    pub duration_ms: u64,
}

/// Attempts to determine duration, sample rate, and channels from a WAV or FLAC file header.
///
/// Returns `None` if the file cannot be opened or its header is unrecognized/incomplete.
#[must_use]
pub fn probe_audio_file(path: &Path) -> Option<ProbedAudio> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < 12 {
        return None;
    }

    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;

    match &magic {
        b"fLaC" => probe_flac(&mut file),
        b"RIFF" => probe_wav(&mut file, file_len),
        _ => None,
    }
}

/// Parses the FLAC `STREAMINFO` metadata block (bytes 0..42).
fn probe_flac(file: &mut File) -> Option<ProbedAudio> {
    let mut header = [0u8; 42];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"fLaC" {
        return None;
    }

    // Block header: bit 7 is last-block flag, bits 0..7 are block type (0 = STREAMINFO).
    let block_type = header[4] & 0x7F;
    let block_len = ((header[5] as usize) << 16) | ((header[6] as usize) << 8) | header[7] as usize;
    if block_type != 0 || block_len < 34 {
        return None;
    }

    // Within STREAMINFO (starting at byte 8), bytes 10..18 (file bytes 18..26) hold:
    // - 20 bits: sample_rate
    // -  3 bits: (channels - 1)
    // -  5 bits: (bits_per_sample - 1)
    // - 36 bits: total_samples
    let b18 = u32::from(header[18]);
    let b19 = u32::from(header[19]);
    let b20 = u32::from(header[20]);
    let sample_rate = (b18 << 12) | (b19 << 4) | (b20 >> 4);
    let channels = u16::from((header[20] >> 1) & 0x07) + 1;

    let total_samples: u64 = (u64::from(header[21] & 0x0F) << 32)
        | (u64::from(header[22]) << 24)
        | (u64::from(header[23]) << 16)
        | (u64::from(header[24]) << 8)
        | u64::from(header[25]);

    if sample_rate == 0 || total_samples == 0 {
        return None;
    }

    let duration_ms = ((u128::from(total_samples) * 1_000) / u128::from(sample_rate)) as u64;
    Some(ProbedAudio {
        sample_rate,
        channels,
        duration_ms,
    })
}

/// Parses a RIFF/WAVE header, falling back to remaining file bytes when `data` size is unfinalized.
fn probe_wav(file: &mut File, file_len: u64) -> Option<ProbedAudio> {
    let mut riff = [0u8; 12];
    file.read_exact(&mut riff).ok()?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return None;
    }

    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut byte_rate: Option<u32> = None;
    let mut data_bytes: Option<u64> = None;

    let mut pos: u64 = 12;
    let mut chunk_hdr = [0u8; 8];
    // Cap chunk iterations to guard against corrupt files.
    for _ in 0..64 {
        if pos.saturating_add(8) > file_len {
            break;
        }
        file.seek(SeekFrom::Start(pos)).ok()?;
        file.read_exact(&mut chunk_hdr).ok()?;
        let id = &chunk_hdr[0..4];
        let size = u32::from_le_bytes([chunk_hdr[4], chunk_hdr[5], chunk_hdr[6], chunk_hdr[7]]);
        let payload_start = pos.saturating_add(8);

        if id == b"fmt " && size >= 16 {
            let mut fmt = [0u8; 16];
            file.read_exact(&mut fmt).ok()?;
            channels = Some(u16::from_le_bytes([fmt[2], fmt[3]]));
            sample_rate = Some(u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]));
            byte_rate = Some(u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]));
        } else if id == b"data" {
            let remaining = file_len.saturating_sub(payload_start);
            let declared = u64::from(size);
            // If recording crashed before finalizing header, `size` is often 0 or 0xFFFF_FFFF.
            let effective = if declared == 0 || declared == u64::from(u32::MAX) {
                remaining
            } else {
                declared.min(remaining)
            };
            data_bytes = Some(effective);
            break;
        }

        let padded = u64::from(size) + (u64::from(size) & 1);
        pos = payload_start.saturating_add(padded);
    }

    let ch = channels?;
    let sr = sample_rate?;
    let br = byte_rate?;
    let db = data_bytes?;
    if ch == 0 || sr == 0 || br == 0 {
        return None;
    }

    let duration_ms = ((u128::from(db) * 1_000) / u128::from(br)) as u64;
    Some(ProbedAudio {
        sample_rate: sr,
        channels: ch,
        duration_ms,
    })
}

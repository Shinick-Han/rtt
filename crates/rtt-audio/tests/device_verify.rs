//! Ignored real-device verification and A-8 performance benchmarks.
//!
//! Run manually with:
//! `cargo test --release -p rtt-audio --test device_verify -- --ignored --nocapture --test-threads=1`
//!
//! Obeys A-9 (<= 3 audible playbacks, <= 2s each, amplitude <= 0.02) and deletes all
//! temporary recorded files immediately via Drop guards.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use rtt_audio::encoder::{AudioFileWriter, CodecKind};
use rtt_audio::{RodioPlayer, WasapiRecorder};
use rtt_session_core::{AudioCodec, CaptureSource, Player, Recorder, RecorderConfig};

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_file(name: &str) -> TempFileGuard {
    let p = std::env::temp_dir().join(format!("rtt-w8-verify-{}-{name}", std::process::id()));
    TempFileGuard(p)
}

#[test]
#[ignore = "real WASAPI hardware verification (Step 4)"]
fn device_a1_a3_a6_a9_real_hardware_verification() {
    // 1. SystemOutput loopback 10-second recording (may be silent; wall-clock check <= 200ms).
    let sys_guard = temp_file("sys-10s.flac");
    {
        let mut rec = WasapiRecorder::new();
        let cfg = RecorderConfig {
            source: CaptureSource::SystemOutput,
            channels: 1,
            codec: AudioCodec::Flac,
        };
        let t0 = Instant::now();
        rec.start(&sys_guard.0, &cfg)
            .expect("start SystemOutput loopback");
        assert!(rec.is_recording());

        let mut max_elapsed_seen = 0u64;
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(250));
            max_elapsed_seen = max_elapsed_seen.max(rec.elapsed_ms());
            let _ = rec.level();
            assert!(
                rec.take_failure().is_none(),
                "unexpected capture failure during 10s loopback"
            );
        }
        let info = rec.stop().expect("stop SystemOutput loopback");
        let wall_ms = t0.elapsed().as_millis() as u64;
        let diff_ms = info.duration_ms.abs_diff(wall_ms);

        println!(
            "[VERIFY][SystemOutput 10s] sample_rate={}Hz ch={} wall={}ms recorded={}ms diff={}ms bytes={} live_elapsed_max={}ms",
            info.sample_rate,
            info.channels,
            wall_ms,
            info.duration_ms,
            diff_ms,
            info.bytes,
            max_elapsed_seen
        );
        assert!(
            diff_ms <= 200,
            "10s loopback drift {diff_ms}ms > 200ms (wall={wall_ms}ms, recorded={}ms)",
            info.duration_ms
        );
        assert!(info.bytes > 42);

        // Open recorded file in muted RodioPlayer (volume 0.0 -> zero playback of user audio).
        let mut player = RodioPlayer::with_volume(0.0);
        let media = player.load(&sys_guard.0).expect("load recorded sys flac");
        let dur_ms = media.duration_ms.expect("sys flac duration");
        assert!(
            dur_ms.abs_diff(info.duration_ms) <= 10,
            "decoded dur={dur_ms}ms vs part={}ms",
            info.duration_ms
        );
        player.seek_to(dur_ms / 2).expect("seek midpoint");
        assert!(player.position_ms().abs_diff(dur_ms / 2) <= 100);
        // Seek near end and let it finish silently (volume = 0.0).
        player
            .seek_to(dur_ms.saturating_sub(150))
            .expect("seek near end");
        player.play();
        let wait_start = Instant::now();
        while !player.is_finished() && wait_start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(player.is_finished(), "muted playback should reach EOF");
        player.unload();
    }
    // Delete system loopback recording immediately before next step.
    drop(sys_guard);

    // 2. Microphone 3-second recording.
    let mic_guard = temp_file("mic-3s.flac");
    {
        let mut rec = WasapiRecorder::new();
        let cfg = RecorderConfig {
            source: CaptureSource::Microphone,
            channels: 1,
            codec: AudioCodec::Flac,
        };
        match rec.start(&mic_guard.0, &cfg) {
            Err(e) if e.kind == rtt_session_core::AudioErrorKind::NoDevice => {
                println!("[VERIFY][Microphone 3s] SKIPPED: NoDevice ({e})");
            }
            Err(e) => panic!("unexpected Microphone start error: {e}"),
            Ok(()) => {
                let t0 = Instant::now();
                thread::sleep(Duration::from_secs(3));
                let info = rec.stop().expect("stop Microphone");
                let wall_ms = t0.elapsed().as_millis() as u64;
                let diff_ms = info.duration_ms.abs_diff(wall_ms);
                println!(
                    "[VERIFY][Microphone 3s] sample_rate={}Hz ch={} wall={}ms recorded={}ms diff={}ms bytes={}",
                    info.sample_rate, info.channels, wall_ms, info.duration_ms, diff_ms, info.bytes
                );
                assert!(
                    diff_ms <= 200,
                    "3s mic drift {diff_ms}ms > 200ms (wall={wall_ms}ms, recorded={}ms)",
                    info.duration_ms
                );

                // Verify decoded duration and seek in muted player (volume = 0.0).
                let mut player = RodioPlayer::with_volume(0.0);
                let media = player.load(&mic_guard.0).expect("load mic flac");
                assert!(
                    media.duration_ms.unwrap_or(0).abs_diff(info.duration_ms) <= 10,
                    "mic decoded duration mismatch"
                );
                player.seek_to(1000).expect("seek mic flac");
                player.unload();
            }
        }
    }
    drop(mic_guard);

    // 3. Single quiet audible playback test strictly within A-9 (1st of <=3, 0.5s <= 2s, amp 0.015 <= 0.02).
    let tone_guard = temp_file("a9-quiet-tone.flac");
    {
        let sr = 48_000u32;
        let frames = (sr as usize * 15) / 10; // 1.5s file
        let mut samples = Vec::with_capacity(frames);
        for i in 0..frames {
            let t = i as f64 / f64::from(sr);
            // Amplitude 0.015 (<= 0.02 per A-9).
            let s =
                ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.015 * 32767.0).round() as i16;
            samples.push(s);
        }
        let mut w =
            AudioFileWriter::create(&tone_guard.0, CodecKind::Flac, sr, 1).expect("create tone");
        w.write_interleaved_i16(&samples).expect("write tone");
        w.finalize().expect("finalize tone");

        let mut player = RodioPlayer::new();
        let info = player.load(&tone_guard.0).expect("load tone");
        assert_eq!(info.duration_ms, Some(1_500));
        assert!(!player.is_playing());

        // Seek to 1.0s and play only the last 0.5s (audible duration 0.5s <= 2s, amplitude 0.015 <= 0.02).
        player.seek_to(1_000).expect("seek tone to 1000ms");
        player.play();
        assert!(player.is_playing());
        let start = Instant::now();
        while !player.is_finished() && start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        let played_ms = start.elapsed().as_millis();
        assert!(player.is_finished(), "audible tone should reach EOF");
        assert!(!player.is_playing());
        assert_eq!(player.position_ms(), 1_500);
        println!(
            "[VERIFY][A-9 Playback] audible_count=1/3 amp=0.015<=0.02 played_ms={played_ms}ms<=2000ms finished=true"
        );
        player.unload();
    }
    drop(tone_guard);
}

#[test]
#[ignore = "A-8 release CPU/size/memory benchmark (Step 5)"]
fn bench_a8_release_encoder_cpu_and_1h_size() {
    let sr = 48_000u32;
    let seconds = 60usize; // 60 seconds simulated audio -> extrapolate x60 for 1 hour.
    let total_frames = sr as usize * seconds;

    // 1. Speech-like signal: multi-harmonic voice envelope + light room noise + 30% silence pauses.
    let mut speech = Vec::with_capacity(total_frames);
    let mut rng: u32 = 0x1234_5678;
    for i in 0..total_frames {
        let sec = i / sr as usize;
        // 30% silence pauses (every 3rd second silent).
        if sec % 10 >= 7 {
            speech.push(0);
            continue;
        }
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((rng >> 16) as i16 as f64 / 32768.0) * 0.01;
        let t = i as f64 / f64::from(sr);
        let f0 = 140.0 + 30.0 * (2.0 * std::f64::consts::PI * 0.5 * t).sin();
        let env = 0.25 * (0.5 + 0.5 * (2.0 * std::f64::consts::PI * 3.0 * t).sin());
        let sig = env
            * ((2.0 * std::f64::consts::PI * f0 * t).sin()
                + 0.5 * (2.0 * std::f64::consts::PI * 2.0 * f0 * t).sin()
                + 0.25 * (2.0 * std::f64::consts::PI * 3.0 * f0 * t).sin())
            + noise;
        speech.push((sig.clamp(-1.0, 1.0) * 32767.0).round() as i16);
    }

    let flac_speech = temp_file("bench-speech-60s.flac");
    let t0 = Instant::now();
    let mut writer =
        AudioFileWriter::create(&flac_speech.0, CodecKind::Flac, sr, 1).expect("create flac");
    for chunk in speech.chunks(480) {
        writer.write_interleaved_i16(chunk).expect("write");
    }
    let speech_info = writer.finalize().expect("finalize");
    let encode_elapsed = t0.elapsed();
    let cpu_pct = (encode_elapsed.as_secs_f64() / seconds as f64) * 100.0;
    let est_1h_speech_mb = (speech_info.bytes as f64 * 60.0) / (1024.0 * 1024.0);

    // 2. Pure silence 60s FLAC.
    let flac_silence = temp_file("bench-silence-60s.flac");
    let t1 = Instant::now();
    let mut sw =
        AudioFileWriter::create(&flac_silence.0, CodecKind::Flac, sr, 1).expect("create silence");
    sw.write_silence_frames(total_frames as u64)
        .expect("write silence");
    let silence_info = sw.finalize().expect("finalize silence");
    let silence_elapsed = t1.elapsed();
    let est_1h_silence_mb = (silence_info.bytes as f64 * 60.0) / (1024.0 * 1024.0);

    // 3. Uncompressed WAV 1h reference size (48kHz, 1ch, 16-bit).
    let wav_1h_mb = (f64::from(sr) * 2.0 * 3600.0) / (1024.0 * 1024.0);

    println!(
        "[BENCH][A-8 60s->1h FLAC 48kHz mono] speech_60s={}B est_1h_speech={:.2}MiB encode_wall={:.1}ms equiv_1core_cpu={:.2}% | silence_60s={}B est_1h_silence={:.2}MiB silence_wall={:.1}ms | wav_1h={:.2}MiB",
        speech_info.bytes,
        est_1h_speech_mb,
        encode_elapsed.as_secs_f64() * 1000.0,
        cpu_pct,
        silence_info.bytes,
        est_1h_silence_mb,
        silence_elapsed.as_secs_f64() * 1000.0,
        wav_1h_mb
    );

    drop(flac_speech);
    drop(flac_silence);
}

#[test]
#[ignore = "AU-1 real-device simultaneous SystemOutput + Microphone recording check (<= 10s)"]
fn au1_dual_system_and_mic_recording_under_10s() {
    use cpal::traits::{DeviceTrait, HostTrait};

    let host = cpal::default_host();
    let out_dev = host
        .default_output_device()
        .expect("default output device required for AU-1");
    let out_cfg = out_dev
        .default_output_config()
        .expect("default output config");
    let in_dev = host
        .default_input_device()
        .expect("default input device required for AU-1");
    let in_cfg = in_dev.default_input_config().expect("default input config");

    // Report only format parameters (never device names or private contents).
    println!(
        "[AU-1][Formats] system_output: rate={}Hz ch={} fmt={:?} | microphone: rate={}Hz ch={} fmt={:?}",
        out_cfg.sample_rate(),
        out_cfg.channels(),
        out_cfg.sample_format(),
        in_cfg.sample_rate(),
        in_cfg.channels(),
        in_cfg.sample_format()
    );

    let sys_guard = temp_file("au1-sys.flac");
    let mic_guard = temp_file("au1-mic.flac");

    let mut sys_rec = WasapiRecorder::new();
    let mut mic_rec = WasapiRecorder::new();
    let sys_cfg = RecorderConfig {
        source: CaptureSource::SystemOutput,
        channels: 1,
        codec: AudioCodec::Flac,
    };
    let mic_cfg = RecorderConfig {
        source: CaptureSource::Microphone,
        channels: 1,
        codec: AudioCodec::Flac,
    };

    let t0 = Instant::now();
    sys_rec.start(&sys_guard.0, &sys_cfg).expect("start sys");
    let offset_ms = t0.elapsed().as_millis();
    mic_rec.start(&mic_guard.0, &mic_cfg).expect("start mic");

    assert!(sys_rec.is_recording());
    assert!(mic_rec.is_recording());

    // Record simultaneously for 5 seconds (strictly <= 10s). Do NOT listen to or analyze contents.
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(250));
        assert!(sys_rec.take_failure().is_none(), "sys capture failed");
        assert!(mic_rec.take_failure().is_none(), "mic capture failed");
    }

    let sys_info = sys_rec.stop().expect("stop sys");
    let mic_info = mic_rec.stop().expect("stop mic");
    let wall_ms = t0.elapsed().as_millis() as u64;

    // Immediately drop guards to delete recorded files without reading or analyzing contents.
    drop(sys_guard);
    drop(mic_guard);

    let sys_diff = sys_info.duration_ms.abs_diff(wall_ms);
    let mic_diff = mic_info.duration_ms.abs_diff(wall_ms);
    println!(
        "[AU-1][Dual 5s] start_offset={}ms wall={}ms | sys={}ms(diff={}ms, rate={}Hz) | mic={}ms(diff={}ms, rate={}Hz)",
        offset_ms,
        wall_ms,
        sys_info.duration_ms,
        sys_diff,
        sys_info.sample_rate,
        mic_info.duration_ms,
        mic_diff,
        mic_info.sample_rate
    );

    assert!(sys_diff <= 200, "sys drift {sys_diff}ms > 200ms");
    assert!(mic_diff <= 200, "mic drift {mic_diff}ms > 200ms");
}

#[test]
#[ignore = "AU-2 real-device dual WasapiActivityMeter resource check (<= 10s, no values saved)"]
fn au2_activity_meter_real_device_under_10s() {
    use std::sync::Arc;

    use rtt_audio::WasapiActivityMeter;
    use rtt_core::{Clock, SystemClock};
    use rtt_session_core::{ActivityMeter, SpeakerParams};

    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let meter = WasapiActivityMeter::new(SpeakerParams::default(), Arc::clone(&clock));
    let t_start = clock.now();
    meter.start().expect("start WasapiActivityMeter");
    // Idempotent second start.
    meter.start().expect("idempotent start");

    assert!(meter.is_running(CaptureSource::SystemOutput));
    assert!(meter.is_running(CaptureSource::Microphone));

    // Run for 5 seconds (strictly <= 10s); never store or log audio/speech values.
    let mut max_query_us = 0u128;
    for _ in 0..25 {
        thread::sleep(Duration::from_millis(200));
        let now = clock.now();
        let from = rtt_core::Timestamp::from_millis(now.as_millis().saturating_sub(1_500));
        let q0 = Instant::now();
        let _s = meter.activity(CaptureSource::SystemOutput, from, now);
        let _m = meter.activity(CaptureSource::Microphone, from, now);
        max_query_us = max_query_us.max(q0.elapsed().as_micros());
        assert!(meter.take_failure().is_none(), "unexpected meter failure");
    }

    let t_end = clock.now();
    let sys_act = meter.activity(CaptureSource::SystemOutput, t_start, t_end);
    let mic_act = meter.activity(CaptureSource::Microphone, t_start, t_end);
    let elapsed_ms = t_end.saturating_elapsed_ms(t_start);

    meter.stop();
    meter.stop(); // Idempotent stop.
    assert!(!meter.is_running(CaptureSource::SystemOutput));
    assert!(!meter.is_running(CaptureSource::Microphone));

    // Only report timing coverage and query latency (no speech/voiced content).
    println!(
        "[AU-2][Meter 5s] wall={}ms sys_covered={}ms(drift={}ms) mic_covered={}ms(drift={}ms) max_query_us={}us",
        elapsed_ms,
        sys_act.covered_ms,
        elapsed_ms.abs_diff(sys_act.covered_ms),
        mic_act.covered_ms,
        elapsed_ms.abs_diff(mic_act.covered_ms),
        max_query_us
    );
    assert!(
        elapsed_ms.abs_diff(sys_act.covered_ms) <= 200,
        "sys coverage drift too large"
    );
    assert!(
        elapsed_ms.abs_diff(mic_act.covered_ms) <= 200,
        "mic coverage drift too large"
    );
    assert!(max_query_us <= 1_000, "activity() lock exceeded 1ms");
}

#[test]
#[ignore = "AU-3 two-track playback sync measurement (release, muted 0.0)"]
fn au3_dual_track_sync_measure_release() {
    use rtt_session_core::TrackSpec;

    let p1 = temp_file("au3-sync-p1.flac");
    let p2 = temp_file("au3-sync-p2.flac");
    let samples = vec![0i16; 48_000 * 2]; // 2.0s silent FLAC
    for guard in [&p1, &p2] {
        let mut w =
            AudioFileWriter::create(&guard.0, CodecKind::Flac, 48_000, 1).expect("create flac");
        w.write_interleaved_i16(&samples).expect("write");
        w.finalize().expect("finalize");
    }

    let mut player = RodioPlayer::with_volume(0.0);
    let mut max_diff_ms = 0u64;
    for offset_ms in [0i64, 250, -250] {
        player
            .load_tracks(&[
                TrackSpec {
                    path: p1.0.clone(),
                    offset_ms: 0,
                },
                TrackSpec {
                    path: p2.0.clone(),
                    offset_ms,
                },
            ])
            .expect("load_tracks");
        player.play();
        for _ in 0..5 {
            thread::sleep(Duration::from_millis(80));
            let pos = player.track_positions_ms();
            max_diff_ms = max_diff_ms.max(pos[0].abs_diff(pos[1]));
        }
        player.seek_to(1_000).expect("seek 1000ms");
        for _ in 0..5 {
            thread::sleep(Duration::from_millis(80));
            let pos = player.track_positions_ms();
            max_diff_ms = max_diff_ms.max(pos[0].abs_diff(pos[1]));
        }
        player.unload();
    }
    println!("[AU-3][Dual Track Sync] offsets=[0, +250, -250] max_position_diff_ms={max_diff_ms}ms (limit <= 30ms)");
    assert!(
        max_diff_ms <= 30,
        "dual track sync diff {max_diff_ms}ms > 30ms"
    );
}

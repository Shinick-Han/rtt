//! WASAPI dual-source voice-activity meter implementing `rtt_session_core::ActivityMeter`
//! (`docs/mic-plan.md` 4.2 AU-2).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, Stream, StreamConfig};
use rtt_core::{Clock, Timestamp};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, AudioErrorKind, CaptureSource, SpeakerParams,
};

use crate::activity::{ActivityConfig, ActivityFrame, ActivityTimeline, SourceMeterCore};
use crate::convert::{
    convert_frame_f32, convert_frame_f64, convert_frame_i16, convert_frame_i32, convert_frame_u16,
    convert_frame_u8,
};
use crate::ring::{audio_ring, AudioRingConsumer, AudioRingProducer};

/// Callback invoked for every analyzed 20ms frame (used by `probes/mic-drill` for `activity.jsonl`).
pub type FrameObserver = Arc<dyn Fn(CaptureSource, ActivityFrame) + Send + Sync>;

struct SourceSlot {
    running: AtomicBool,
    failed: AtomicBool,
    timeline: Mutex<ActivityTimeline>,
    format: Mutex<Option<(u32, u16)>>,
}

impl SourceSlot {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            timeline: Mutex::new(ActivityTimeline::new()),
            format: Mutex::new(None),
        }
    }
}

struct SharedMeter {
    sys: SourceSlot,
    mic: SourceSlot,
    stop_requested: AtomicBool,
    pending_failure: Mutex<Option<AudioError>>,
    observer: Mutex<Option<FrameObserver>>,
}

impl SharedMeter {
    fn new() -> Self {
        Self {
            sys: SourceSlot::new(),
            mic: SourceSlot::new(),
            stop_requested: AtomicBool::new(false),
            pending_failure: Mutex::new(None),
            observer: Mutex::new(None),
        }
    }

    fn slot(&self, source: CaptureSource) -> &SourceSlot {
        match source {
            CaptureSource::SystemOutput => &self.sys,
            CaptureSource::Microphone => &self.mic,
        }
    }

    fn record_failure(&self, source: CaptureSource, err: AudioError) {
        let slot = self.slot(source);
        slot.failed.store(true, Ordering::Release);
        slot.running.store(false, Ordering::Release);
        let mut guard = self
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(err);
        }
    }

    fn emit_observer(&self, source: CaptureSource, frame: ActivityFrame) {
        let obs = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(cb) = obs {
            cb(source, frame);
        }
    }
}

struct MeterRuntime {
    // Dropped before joining worker so cpal callbacks stop cleanly first.
    _sys_stream: Option<Stream>,
    _mic_stream: Option<Stream>,
    worker: Option<JoinHandle<()>>,
}

struct OpenedSource {
    stream: Stream,
    consumer: AudioRingConsumer,
    sample_rate: u32,
    channels: u16,
}

/// Independent WASAPI voice-activity meter for system output loopback and microphone (AU-2).
///
/// Opens its own shared-mode capture streams (independent of [`crate::WasapiRecorder`]) and
/// runs a single lightweight background thread computing 20ms mono RMS (dBFS), 10-second
/// 10th-percentile noise floor, voiced flags, and a fixed 120-second binary-searchable timeline.
pub struct WasapiActivityMeter {
    config: ActivityConfig,
    clock: Arc<dyn Clock>,
    shared: Arc<SharedMeter>,
    runtime: Mutex<Option<MeterRuntime>>,
}

impl WasapiActivityMeter {
    /// Creates a stopped [`WasapiActivityMeter`] configured from `params` and `clock`.
    #[must_use]
    pub fn new(params: SpeakerParams, clock: Arc<dyn Clock>) -> Self {
        Self {
            config: ActivityConfig {
                floor_margin_db: params.floor_margin_db,
                abs_floor_db: params.abs_floor_db,
            },
            clock,
            shared: Arc::new(SharedMeter::new()),
            runtime: Mutex::new(None),
        }
    }

    /// Attaches an optional observer called for every completed 20ms frame (`probes/mic-drill`).
    #[must_use]
    pub fn with_frame_observer(self, observer: FrameObserver) -> Self {
        let mut guard = self
            .shared
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(observer);
        drop(guard);
        self
    }

    /// Returns `(sample_rate, device_channels)` of `source` if opened during the latest start.
    #[must_use]
    pub fn device_format(&self, source: CaptureSource) -> Option<(u32, u16)> {
        *self
            .shared
            .slot(source)
            .format
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for WasapiActivityMeter {
    fn drop(&mut self) {
        self.stop();
    }
}

impl ActivityMeter for WasapiActivityMeter {
    fn start(&self) -> Result<(), AudioError> {
        let mut rt_guard = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if rt_guard.is_some() {
            return Ok(());
        }

        self.shared.stop_requested.store(false, Ordering::Release);
        self.shared.sys.failed.store(false, Ordering::Release);
        self.shared.mic.failed.store(false, Ordering::Release);
        *self
            .shared
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

        let sys_res = open_meter_source(CaptureSource::SystemOutput, Arc::clone(&self.shared));
        let mic_res = open_meter_source(CaptureSource::Microphone, Arc::clone(&self.shared));

        let (sys_opened, mic_opened) = match (sys_res, mic_res) {
            (Err(e_sys), Err(e_mic)) => {
                // Neither source opened -> return error (prefer NoDevice if present).
                if e_sys.kind == AudioErrorKind::NoDevice {
                    return Err(e_sys);
                }
                if e_mic.kind == AudioErrorKind::NoDevice {
                    return Err(e_mic);
                }
                return Err(e_sys);
            }
            (s, m) => (s.ok(), m.ok()),
        };

        let start_ts = self.clock.now();

        let (sys_stream, sys_worker_src) = match sys_opened {
            Some(opened) => {
                if let Err(err) = opened.stream.play() {
                    log::warn!("rtt-audio meter SystemOutput play failed: {err}");
                    (None, None)
                } else {
                    self.shared.sys.running.store(true, Ordering::Release);
                    *self
                        .shared
                        .sys
                        .format
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((opened.sample_rate, opened.channels));
                    (
                        Some(opened.stream),
                        Some((opened.consumer, opened.sample_rate)),
                    )
                }
            }
            None => (None, None),
        };

        let (mic_stream, mic_worker_src) = match mic_opened {
            Some(opened) => {
                if let Err(err) = opened.stream.play() {
                    log::warn!("rtt-audio meter Microphone play failed: {err}");
                    (None, None)
                } else {
                    self.shared.mic.running.store(true, Ordering::Release);
                    *self
                        .shared
                        .mic
                        .format
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((opened.sample_rate, opened.channels));
                    (
                        Some(opened.stream),
                        Some((opened.consumer, opened.sample_rate)),
                    )
                }
            }
            None => (None, None),
        };

        if sys_stream.is_none() && mic_stream.is_none() {
            self.shared.sys.running.store(false, Ordering::Release);
            self.shared.mic.running.store(false, Ordering::Release);
            return Err(AudioError::new(
                AudioErrorKind::Backend,
                "failed to start either activity metering stream",
            ));
        }

        let shared_worker = Arc::clone(&self.shared);
        let clock_worker = Arc::clone(&self.clock);
        let config = self.config;
        let worker = thread::Builder::new()
            .name("rtt-audio-meter".to_owned())
            .spawn(move || {
                run_meter_loop(
                    config,
                    clock_worker,
                    start_ts,
                    sys_worker_src,
                    mic_worker_src,
                    shared_worker,
                );
            })
            .map_err(|e| {
                self.shared.sys.running.store(false, Ordering::Release);
                self.shared.mic.running.store(false, Ordering::Release);
                AudioError::new(
                    AudioErrorKind::Backend,
                    format!("failed to spawn activity meter thread: {e}"),
                )
            })?;

        *rt_guard = Some(MeterRuntime {
            _sys_stream: sys_stream,
            _mic_stream: mic_stream,
            worker: Some(worker),
        });
        Ok(())
    }

    fn stop(&self) {
        let mut rt_guard = self
            .runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(mut rt) = rt_guard.take() else {
            return;
        };
        drop(rt_guard);

        self.shared.stop_requested.store(true, Ordering::Release);
        drop(rt._sys_stream.take());
        drop(rt._mic_stream.take());
        if let Some(handle) = rt.worker.take() {
            let _ = handle.join();
        }
        self.shared.sys.running.store(false, Ordering::Release);
        self.shared.mic.running.store(false, Ordering::Release);
    }

    fn is_running(&self, source: CaptureSource) -> bool {
        self.shared.slot(source).running.load(Ordering::Acquire)
    }

    fn activity(&self, source: CaptureSource, from: Timestamp, to: Timestamp) -> Activity {
        let guard = self
            .shared
            .slot(source)
            .timeline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let win = guard.query(from, to);
        Activity {
            voiced_ms: win.voiced_ms,
            covered_ms: win.covered_ms,
        }
    }

    fn take_failure(&self) -> Option<AudioError> {
        self.shared
            .pending_failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

fn run_meter_loop(
    config: ActivityConfig,
    clock: Arc<dyn Clock>,
    start_ts: Timestamp,
    mut sys_src: Option<(AudioRingConsumer, u32)>,
    mut mic_src: Option<(AudioRingConsumer, u32)>,
    shared: Arc<SharedMeter>,
) {
    let mut sys_core = SourceMeterCore::new(config);
    if let Some((_, rate)) = &sys_src {
        sys_core.start(start_ts, *rate);
    }

    let mut mic_core = SourceMeterCore::new(config);
    if let Some((_, rate)) = &mic_src {
        mic_core.start(start_ts, *rate);
    }

    let mut scratch = vec![0i16; 4096];
    let mut batch: Vec<ActivityFrame> = Vec::with_capacity(64);

    while !shared.stop_requested.load(Ordering::Acquire) {
        let now = clock.now();
        let mut any_active = false;

        if sys_core.is_active() {
            if shared.sys.failed.load(Ordering::Acquire) {
                sys_core.stop();
                sys_src = None;
            } else if let Some((cons, _)) = &mut sys_src {
                any_active = true;
                process_source_tick(
                    CaptureSource::SystemOutput,
                    cons,
                    &mut sys_core,
                    now,
                    &mut scratch,
                    &mut batch,
                    &shared,
                );
            }
        }

        if mic_core.is_active() {
            if shared.mic.failed.load(Ordering::Acquire) {
                mic_core.stop();
                mic_src = None;
            } else if let Some((cons, _)) = &mut mic_src {
                any_active = true;
                process_source_tick(
                    CaptureSource::Microphone,
                    cons,
                    &mut mic_core,
                    now,
                    &mut scratch,
                    &mut batch,
                    &shared,
                );
            }
        }

        if !any_active {
            break;
        }
        thread::sleep(Duration::from_millis(12));
    }

    sys_core.stop();
    mic_core.stop();
    shared.sys.running.store(false, Ordering::Release);
    shared.mic.running.store(false, Ordering::Release);
}

fn process_source_tick(
    source: CaptureSource,
    consumer: &mut AudioRingConsumer,
    core: &mut SourceMeterCore,
    now: Timestamp,
    scratch: &mut [i16],
    batch: &mut Vec<ActivityFrame>,
    shared: &SharedMeter,
) {
    batch.clear();

    // Drain ring buffer outside the timeline mutex so the lock is held for microseconds only.
    let mut got_audio = false;
    let mut temp_tl = TempCollector(batch);
    loop {
        let popped = consumer.pop_interleaved(scratch);
        if popped == 0 {
            break;
        }
        got_audio = true;
        // Account for dropped frames (if any) via silence padding on the next timestamp step.
        let _ = consumer.take_dropped_frames();
        ingest_into_batch(core, &scratch[..popped], now, &mut temp_tl);
    }

    if !got_audio {
        tick_idle_into_batch(core, now, &mut temp_tl);
    }

    if !batch.is_empty() {
        {
            let mut tl = shared
                .slot(source)
                .timeline
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for &frame in batch.iter() {
                tl.push(frame);
            }
        }
        for &frame in batch.iter() {
            shared.emit_observer(source, frame);
        }
    }
}

struct TempCollector<'a>(&'a mut Vec<ActivityFrame>);

fn ingest_into_batch(
    core: &mut SourceMeterCore,
    samples: &[i16],
    now: Timestamp,
    out: &mut TempCollector<'_>,
) {
    // Use a minimal 1-frame scratch timeline so we collect emitted frames without holding the lock.
    let mut sink = ActivityTimeline::with_capacity(1);
    core.ingest_samples(samples, now, &mut sink, |frame| out.0.push(frame));
}

fn tick_idle_into_batch(core: &mut SourceMeterCore, now: Timestamp, out: &mut TempCollector<'_>) {
    let mut sink = ActivityTimeline::with_capacity(1);
    core.tick_idle(now, &mut sink, |frame| out.0.push(frame));
}

fn open_meter_source(
    source: CaptureSource,
    shared: Arc<SharedMeter>,
) -> Result<OpenedSource, AudioError> {
    let host = cpal::default_host();
    let (device, supported) = match source {
        CaptureSource::SystemOutput => {
            let dev = host.default_output_device().ok_or_else(|| {
                AudioError::new(
                    AudioErrorKind::NoDevice,
                    "no default system output device for activity meter",
                )
            })?;
            let cfg = dev.default_output_config().map_err(map_cpal_err)?;
            (dev, cfg)
        }
        CaptureSource::Microphone => {
            let dev = host.default_input_device().ok_or_else(|| {
                AudioError::new(
                    AudioErrorKind::NoDevice,
                    "no default microphone input device for activity meter",
                )
            })?;
            let cfg = dev.default_input_config().map_err(map_cpal_err)?;
            (dev, cfg)
        }
    };

    let sample_rate = supported.sample_rate();
    let dev_channels = supported.channels().max(1);
    let in_channels = usize::from(dev_channels);
    let sample_format = supported.sample_format();
    let stream_config: StreamConfig = supported.into();

    // 1-second mono lock-free SPSC ring (~96 KiB at 48 kHz).
    let capacity_frames = (sample_rate as usize).max(16_384);
    let (producer, consumer) = audio_ring(capacity_frames, 1);

    let stream = build_mono_meter_stream(
        &device,
        stream_config,
        sample_format,
        in_channels,
        producer,
        source,
        shared,
    )?;

    Ok(OpenedSource {
        stream,
        consumer,
        sample_rate,
        channels: dev_channels,
    })
}

fn build_mono_meter_stream(
    device: &cpal::Device,
    stream_config: StreamConfig,
    sample_format: SampleFormat,
    in_channels: usize,
    mut producer: AudioRingProducer,
    source: CaptureSource,
    shared: Arc<SharedMeter>,
) -> Result<Stream, AudioError> {
    let err_callback = move |err: cpal::Error| {
        if err.kind() == cpal::ErrorKind::Xrun {
            return;
        }
        log::warn!("rtt-audio activity meter {source:?} stream error: {err}");
        shared.record_failure(source, map_cpal_err(err));
    };

    let res = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_f32(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_i16(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            stream_config,
            move |data: &[i32], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_i32(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I24 => device.build_input_stream(
            stream_config,
            move |data: &[cpal::I24], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let mut sum = 0i64;
                    for &s in frame {
                        sum += i64::from(s.to_sample::<i16>());
                    }
                    out[0] = (sum / (frame.len() as i64))
                        .clamp(i64::from(i16::MIN), i64::from(i16::MAX))
                        as i16;
                    producer.push_one_frame(&out[..1]);
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            stream_config,
            move |data: &[u16], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_u16(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::F64 => device.build_input_stream(
            stream_config,
            move |data: &[f64], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_f64(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U8 => device.build_input_stream(
            stream_config,
            move |data: &[u8], _| {
                let mut out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if convert_frame_u8(frame, 1, &mut out) == 1 {
                        producer.push_one_frame(&out[..1]);
                    }
                }
            },
            err_callback,
            None,
        ),
        other => {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                format!("unsupported meter sample format: {other:?}"),
            ));
        }
    };

    res.map_err(map_cpal_err)
}

fn map_cpal_err(err: cpal::Error) -> AudioError {
    let kind = match err.kind() {
        cpal::ErrorKind::DeviceNotAvailable => AudioErrorKind::NoDevice,
        cpal::ErrorKind::UnsupportedConfig | cpal::ErrorKind::UnsupportedOperation => {
            AudioErrorKind::Unsupported
        }
        cpal::ErrorKind::DeviceBusy => AudioErrorKind::Busy,
        _ => AudioErrorKind::Backend,
    };
    AudioError::new(kind, format!("activity meter backend error: {err}"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;

    use rtt_core::SystemClock;

    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    struct FakeUtcClock(AtomicI64);

    impl FakeUtcClock {
        fn new(start_ms: i64) -> Self {
            Self(AtomicI64::new(start_ms))
        }

        fn advance(&self, delta_ms: i64) {
            self.0.fetch_add(delta_ms, Ordering::SeqCst);
        }
    }

    impl Clock for FakeUtcClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn au2_wasapi_activity_meter_is_send_sync_and_idempotent_when_stopped() {
        assert_send_sync::<WasapiActivityMeter>();
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock));
        assert!(!meter.is_running(CaptureSource::SystemOutput));
        assert!(!meter.is_running(CaptureSource::Microphone));
        assert!(meter.take_failure().is_none());
        // Stop while already stopped is idempotent.
        meter.stop();
        meter.stop();
        let act = meter.activity(
            CaptureSource::SystemOutput,
            Timestamp::from_millis(0),
            Timestamp::from_millis(1000),
        );
        assert_eq!(act, Activity::default());
    }

    #[test]
    fn au2_single_source_failure_stops_only_that_source_and_reports_once() {
        let clock = Arc::new(FakeUtcClock::new(10_000));
        let shared = Arc::new(SharedMeter::new());
        shared.sys.running.store(true, Ordering::Release);
        shared.mic.running.store(true, Ordering::Release);

        let (mut sys_prod, sys_cons) = audio_ring(48_000, 1);
        let (mut mic_prod, mic_cons) = audio_ring(48_000, 1);

        let shared_worker = Arc::clone(&shared);
        let clock_worker: Arc<dyn Clock> = clock.clone();
        let handle = thread::spawn(move || {
            run_meter_loop(
                ActivityConfig::default(),
                clock_worker,
                Timestamp::from_millis(10_000),
                Some((sys_cons, 48_000)),
                Some((mic_cons, 48_000)),
                shared_worker,
            );
        });

        // Push 200ms of audio on both sources.
        let tone = vec![8_000i16; 960]; // 20ms @ 48kHz
        for _ in 0..10 {
            clock.advance(20);
            sys_prod.push_interleaved(&tone);
            mic_prod.push_interleaved(&tone);
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(30));

        // Simulate microphone disconnect ONLY.
        shared.record_failure(
            CaptureSource::Microphone,
            AudioError::new(AudioErrorKind::NoDevice, "mic unplugged"),
        );

        assert!(!shared.mic.running.load(Ordering::Acquire));
        assert!(shared.sys.running.load(Ordering::Acquire));

        // Continue advancing 200ms on SystemOutput only.
        for _ in 0..10 {
            clock.advance(20);
            sys_prod.push_interleaved(&tone);
            thread::sleep(Duration::from_millis(2));
        }
        thread::sleep(Duration::from_millis(30));

        shared.stop_requested.store(true, Ordering::Release);
        let _ = handle.join();

        // SystemOutput kept covering [10_200, 10_400) while Microphone stopped at 10_200.
        let sys_after = shared.sys.timeline.lock().expect("sys lock").query(
            Timestamp::from_millis(10_200),
            Timestamp::from_millis(10_400),
        );
        let mic_after = shared.mic.timeline.lock().expect("mic lock").query(
            Timestamp::from_millis(10_200),
            Timestamp::from_millis(10_400),
        );

        assert!(
            sys_after.covered_ms >= 160,
            "SystemOutput must continue after Microphone fails: {:?}",
            sys_after
        );
        assert_eq!(
            mic_after.covered_ms, 0,
            "Failed Microphone must stop accumulating covered_ms: {:?}",
            mic_after
        );

        let err = shared
            .pending_failure
            .lock()
            .expect("err lock")
            .take()
            .expect("failure reported once");
        assert_eq!(err.kind, AudioErrorKind::NoDevice);
        assert!(
            shared
                .pending_failure
                .lock()
                .expect("err lock")
                .take()
                .is_none(),
            "second take_failure must be None"
        );
    }
}

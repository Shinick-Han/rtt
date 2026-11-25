//! [`rtt_core::CaptionSource`] implementation backed by Windows Live Captions (T1.6).

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use log::{debug, info, warn};
use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Config, SourceStatus, StopToken, SystemClock,
};

use crate::controller::{ControllerError, LiveCaptionsController};
use crate::segmenter::{Segmenter, CLOSE_SETTLE_MS};
use crate::uia::{UiaCaptionReader, UiaError};

/// Reconnect backoff schedule in seconds after `SourceStatus::Lost` (section 7.1).
pub const RECONNECT_BACKOFF_SECS: &[u64] = &[2, 5, 10, 30];

const STOP_POLL_SLICE: Duration = Duration::from_millis(50);

/// Runtime configuration for [`LiveCaptionsSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCaptionsConfig {
    /// Polling interval in milliseconds (default: 50 ms).
    pub poll_interval_ms: u64,
    /// Whether to fix bounds, minimize, and set `WS_EX_TOOLWINDOW` on Live Captions.
    pub hide_live_captions: bool,
    /// Maximum time to wait for `LiveCaptionsDesktopWindow` and first `CaptionsTextBlock` read.
    pub startup_timeout: Duration,
    /// Maximum brief settle window after launching a fresh `LiveCaptions.exe` whose first read
    /// is empty, allowing Windows Live Captions' initial idle/guidance string (observed in G-UIA)
    /// to populate before sealing the S7 baseline and emitting `SourceStatus::Ready`.
    pub baseline_settle_timeout: Duration,
    /// Settle delay in milliseconds before promoting the trailing punctuated sentence in the
    /// window to `Phase::Closed` (default: [`CLOSE_SETTLE_MS`] = 400 ms).
    pub close_settle_ms: u64,
    /// Backoff delays applied between reconnect attempts after `SourceStatus::Lost`.
    pub reconnect_backoff: Vec<Duration>,
}

impl Default for LiveCaptionsConfig {
    fn default() -> Self {
        Self {
            poll_interval_ms: 50,
            hide_live_captions: true,
            startup_timeout: Duration::from_secs(15),
            baseline_settle_timeout: Duration::from_millis(1500),
            close_settle_ms: CLOSE_SETTLE_MS,
            reconnect_backoff: RECONNECT_BACKOFF_SECS
                .iter()
                .map(|&s| Duration::from_secs(s))
                .collect(),
        }
    }
}

impl LiveCaptionsConfig {
    /// Builds a [`LiveCaptionsConfig`] from the shared workspace [`rtt_core::Config`].
    #[must_use]
    pub fn from_core_config(config: &Config) -> Self {
        Self {
            poll_interval_ms: config.poll_interval_ms.max(1),
            hide_live_captions: config.hide_live_captions,
            ..Self::default()
        }
    }
}

/// Internal connection outcome used to keep `LiveCaptionsSource` testable without Win32 UIA.
#[derive(Debug)]
enum ConnectError {
    Unavailable(String),
    Transient(String),
    Stopped,
}

#[derive(Debug)]
struct ConnectedSnapshot {
    initial_text: String,
    launched_by_us: bool,
}

trait CaptionBackend {
    fn connect(
        &mut self,
        timeout: Duration,
        hide: bool,
        stop: &StopToken,
    ) -> Result<ConnectedSnapshot, ConnectError>;

    fn read_text(&mut self) -> Result<String, String>;

    fn disconnect(&mut self);
}

trait BackendFactory: Send {
    fn create(self: Box<Self>) -> Box<dyn CaptionBackend>;
}

struct Win32BackendFactory;

impl BackendFactory for Win32BackendFactory {
    fn create(self: Box<Self>) -> Box<dyn CaptionBackend> {
        Box::new(Win32Backend::new())
    }
}

struct Win32Backend {
    reader: Option<UiaCaptionReader>,
    controller: Option<LiveCaptionsController>,
}

impl Win32Backend {
    fn new() -> Self {
        Self {
            reader: None,
            controller: None,
        }
    }
}

impl CaptionBackend for Win32Backend {
    fn connect(
        &mut self,
        timeout: Duration,
        hide: bool,
        stop: &StopToken,
    ) -> Result<ConnectedSnapshot, ConnectError> {
        let start = Instant::now();
        self.disconnect();

        if self.reader.is_none() {
            let reader =
                UiaCaptionReader::new().map_err(|e| ConnectError::Transient(e.to_string()))?;
            self.reader = Some(reader);
        }

        let mut controller =
            LiveCaptionsController::attach_or_launch(timeout, stop).map_err(|err| match err {
                ControllerError::Unavailable(reason) => ConnectError::Unavailable(reason),
                ControllerError::Stopped => ConnectError::Stopped,
                ControllerError::StartupTimeout(_) | ControllerError::Win32(_) => {
                    ConnectError::Transient(err.to_string())
                }
            })?;

        let launched_by_us = controller.launched_by_us();
        let hwnd = controller.hwnd();
        let remaining = timeout.saturating_sub(start.elapsed());

        let reader = self
            .reader
            .as_mut()
            .ok_or_else(|| ConnectError::Transient("UIA reader not initialized".to_string()))?;

        // G-UIA finding: LiveCaptionsDesktopWindow appears in ~110ms, whereas CaptionsTextBlock
        // takes ~2.6-5.5s (and the window handle may be recreated during startup). Wait for the
        // first successful read BEFORE emitting SourceStatus::Ready.
        let (_resolved_hwnd, initial_text) = reader
            .wait_for_first_read(hwnd, remaining, stop)
            .map_err(|err| match err {
                UiaError::Stopped => ConnectError::Stopped,
                other => ConnectError::Transient(other.to_string()),
            })?;
        let _ = controller.refresh_hwnd();

        if hide {
            if let Err(err) = controller.fix_and_hide() {
                warn!("failed to hide Live Captions window: {err}");
            }
        }

        self.controller = Some(controller);
        Ok(ConnectedSnapshot {
            initial_text,
            launched_by_us,
        })
    }

    fn read_text(&mut self) -> Result<String, String> {
        let controller = self
            .controller
            .as_mut()
            .ok_or_else(|| "Live Captions controller not connected".to_string())?;
        if !controller.is_alive() && controller.refresh_hwnd().is_none() {
            return Err("LiveCaptionsDesktopWindow closed".to_string());
        }
        let hwnd = controller.hwnd();
        let reader = self
            .reader
            .as_mut()
            .ok_or_else(|| "UIA reader not initialized".to_string())?;
        reader.read_text(hwnd).map_err(|e| e.to_string())
    }

    fn disconnect(&mut self) {
        if let Some(reader) = self.reader.as_mut() {
            reader.invalidate_cache();
        }
        if let Some(mut controller) = self.controller.take() {
            controller.shutdown();
        }
    }
}

/// Live Captions [`CaptionSource`] combining window control, UIA reading, and segmentation.
pub struct LiveCaptionsSource {
    config: LiveCaptionsConfig,
    clock: Arc<dyn Clock>,
    backend_factory: Box<dyn BackendFactory>,
}

impl LiveCaptionsSource {
    /// Creates a [`LiveCaptionsSource`] with the given configuration and the real system clock.
    #[must_use]
    pub fn new(config: LiveCaptionsConfig) -> Self {
        Self {
            config,
            clock: Arc::new(SystemClock),
            backend_factory: Box::new(Win32BackendFactory),
        }
    }

    /// Creates a [`LiveCaptionsSource`] configured from [`rtt_core::Config`].
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        Self::new(LiveCaptionsConfig::from_core_config(config))
    }

    /// Replaces the clock used to timestamp emitted [`rtt_core::SentenceUpdate`] events.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    #[cfg(test)]
    fn with_backend<B: CaptionBackend + Send + 'static>(
        config: LiveCaptionsConfig,
        clock: Arc<dyn Clock>,
        backend: B,
    ) -> Self {
        struct ReadyBackend<T>(T);
        impl<T: CaptionBackend + Send + 'static> BackendFactory for ReadyBackend<T> {
            fn create(self: Box<Self>) -> Box<dyn CaptionBackend> {
                Box::new(self.0)
            }
        }

        Self {
            config,
            clock,
            backend_factory: Box::new(ReadyBackend(backend)),
        }
    }
}

impl CaptionSource for LiveCaptionsSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        let Self {
            config,
            clock,
            backend_factory,
        } = *self;
        let mut backend = backend_factory.create();

        sink(CaptionEvent::Status(SourceStatus::Starting));

        let mut segmenter = Segmenter::new().with_close_settle_ms(config.close_settle_ms);
        let mut backoff_idx = 0usize;
        let mut ever_connected = false;
        let poll_interval = Duration::from_millis(config.poll_interval_ms.max(1));

        while !stop.is_stopped() {
            match backend.connect(config.startup_timeout, config.hide_live_captions, &stop) {
                Ok(connected) => {
                    backoff_idx = 0;

                    // G-UIA finding: right after launching LiveCaptions.exe, CaptionsTextBlock
                    // often reads empty ("") for ~0.5-1.5s before populating its idle/guidance
                    // string. Settle briefly before seeding the S7 baseline and emitting Ready.
                    let baseline_text = settle_startup_baseline(
                        backend.as_mut(),
                        connected.initial_text,
                        connected.launched_by_us,
                        config.baseline_settle_timeout,
                        poll_interval,
                        &stop,
                    );
                    if stop.is_stopped() {
                        break;
                    }

                    if ever_connected {
                        segmenter.reset_for_reconnect(&baseline_text);
                    } else {
                        segmenter.seed_baseline(&baseline_text);
                        ever_connected = true;
                    }

                    info!(
                        "LiveCaptionsSource ready (launched_by_us={}, baseline_len={})",
                        connected.launched_by_us,
                        baseline_text.len()
                    );
                    sink(CaptionEvent::Status(SourceStatus::Ready));

                    // Steady-state polling loop.
                    let mut next_tick = Instant::now();
                    while !stop.is_stopped() {
                        match backend.read_text() {
                            Ok(raw) => {
                                let at = clock.now();
                                let updates = segmenter.push_snapshot(&raw, at);
                                for update in updates {
                                    debug!(
                                        "emit sentence id={} phase={:?} len={}",
                                        update.id,
                                        update.phase,
                                        update.text.len()
                                    );
                                    sink(CaptionEvent::Sentence(update));
                                }
                            }
                            Err(reason) => {
                                warn!("Live Captions connection lost: {reason}");
                                backend.disconnect();
                                if !stop.is_stopped() {
                                    sink(CaptionEvent::Status(SourceStatus::Lost { reason }));
                                }
                                break;
                            }
                        }

                        next_tick += poll_interval;
                        let now = Instant::now();
                        if next_tick > now {
                            sleep_with_stop(next_tick - now, &stop);
                        } else {
                            next_tick = now;
                        }
                    }
                }
                Err(ConnectError::Unavailable(reason)) => {
                    warn!("Live Captions unavailable: {reason}");
                    sink(CaptionEvent::Status(SourceStatus::Unavailable { reason }));
                    break;
                }
                Err(ConnectError::Stopped) => {
                    break;
                }
                Err(ConnectError::Transient(reason)) => {
                    warn!("Live Captions connection attempt failed: {reason}");
                    backend.disconnect();
                    sink(CaptionEvent::Status(SourceStatus::Lost { reason }));
                }
            }

            if stop.is_stopped() {
                break;
            }

            let delay = next_backoff_delay(&config.reconnect_backoff, &mut backoff_idx);
            debug!("waiting {delay:?} before reconnecting to Live Captions");
            sleep_with_stop(delay, &stop);
        }

        backend.disconnect();
    }
}

/// Allows a freshly launched Live Captions window whose initial `CaptionsTextBlock` read is empty
/// to settle its startup guidance string into the S7 baseline before `SourceStatus::Ready`.
fn settle_startup_baseline(
    backend: &mut dyn CaptionBackend,
    initial_text: String,
    launched_by_us: bool,
    settle_timeout: Duration,
    poll_interval: Duration,
    stop: &StopToken,
) -> String {
    if !launched_by_us || !initial_text.trim().is_empty() || settle_timeout.is_zero() {
        return initial_text;
    }

    let deadline = Instant::now() + settle_timeout;
    let mut latest = initial_text;
    let mut stable_non_empty_reads = 0u32;

    while !stop.is_stopped() && Instant::now() < deadline {
        sleep_with_stop(poll_interval.min(STOP_POLL_SLICE), stop);
        if stop.is_stopped() {
            break;
        }
        match backend.read_text() {
            Ok(text) => {
                if !text.trim().is_empty() {
                    if text == latest {
                        stable_non_empty_reads += 1;
                        if stable_non_empty_reads >= 2 {
                            return latest;
                        }
                    } else {
                        latest = text;
                        stable_non_empty_reads = 0;
                    }
                }
            }
            Err(_) => break,
        }
    }

    latest
}

fn next_backoff_delay(schedule: &[Duration], index: &mut usize) -> Duration {
    if schedule.is_empty() {
        return Duration::from_secs(2);
    }
    let delay = schedule[(*index).min(schedule.len() - 1)];
    if *index + 1 < schedule.len() {
        *index += 1;
    }
    delay
}

fn sleep_with_stop(duration: Duration, stop: &StopToken) {
    let deadline = Instant::now() + duration;
    while !stop.is_stopped() {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        thread::sleep(remaining.min(STOP_POLL_SLICE));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use rtt_core::{Phase, SentenceId, Timestamp};
    use rtt_testkit::ManualClock;

    use super::*;

    struct ScriptedBackend {
        connects: VecDeque<Result<ConnectedSnapshot, ConnectError>>,
        reads: VecDeque<Result<String, String>>,
        disconnects: Arc<Mutex<u32>>,
    }

    impl CaptionBackend for ScriptedBackend {
        fn connect(
            &mut self,
            _timeout: Duration,
            _hide: bool,
            stop: &StopToken,
        ) -> Result<ConnectedSnapshot, ConnectError> {
            if stop.is_stopped() {
                return Err(ConnectError::Stopped);
            }
            self.connects
                .pop_front()
                .unwrap_or(Err(ConnectError::Stopped))
        }

        fn read_text(&mut self) -> Result<String, String> {
            self.reads
                .pop_front()
                .unwrap_or_else(|| Err("eof".to_string()))
        }

        fn disconnect(&mut self) {
            if let Ok(mut n) = self.disconnects.lock() {
                *n += 1;
            }
        }
    }

    #[test]
    fn emits_starting_ready_settles_guidance_and_recovers_after_lost() {
        let disconnects = Arc::new(Mutex::new(0u32));
        let backend = ScriptedBackend {
            connects: VecDeque::from([
                // First connect: launched by us with empty initial read, then guidance settles.
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
                // Second connect after Lost: fresh window with guidance already shown.
                Ok(ConnectedSnapshot {
                    initial_text: "Ready to caption in English (United States)".to_string(),
                    launched_by_us: true,
                }),
            ]),
            reads: VecDeque::from([
                // Settle reads before Ready: empty -> guidance -> same guidance x2 -> settled!
                Ok("Ready to caption in English (United States)".to_string()),
                Ok("Ready to caption in English (United States)".to_string()),
                Ok("Ready to caption in English (United States)".to_string()),
                // Steady-state reads after Ready:
                Ok("Ready to caption in English (United States)".to_string()),
                Ok("First spoken sentence.".to_string()),
                Err("window closed".to_string()),
                // After reconnect:
                Ok("Ready to caption in English (United States)".to_string()),
                Ok("Second spoken sentence.".to_string()),
            ]),
            disconnects: Arc::clone(&disconnects),
        };

        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 5,
            hide_live_captions: true,
            startup_timeout: Duration::from_secs(1),
            baseline_settle_timeout: Duration::from_millis(200),
            close_settle_ms: 0,
            reconnect_backoff: vec![Duration::from_millis(10)],
        };

        let clock = Arc::new(ManualClock::from_millis(1_000));
        let source = Box::new(LiveCaptionsSource::with_backend(cfg, clock, backend));

        let events = Arc::new(Mutex::new(Vec::<CaptionEvent>::new()));
        let sink_events = Arc::clone(&events);
        let stop = StopToken::new();
        let stop_on_second = stop.clone();

        source.run(
            Box::new(move |ev| {
                let done = matches!(
                    &ev,
                    CaptionEvent::Sentence(u) if u.id == SentenceId(2) && u.phase == Phase::Closed
                );
                sink_events.lock().unwrap().push(ev);
                if done {
                    stop_on_second.stop();
                }
            }),
            stop,
        );

        let recorded = events.lock().unwrap().clone();
        assert_eq!(recorded[0], CaptionEvent::Status(SourceStatus::Starting));
        assert_eq!(recorded[1], CaptionEvent::Status(SourceStatus::Ready));
        assert_eq!(
            recorded[2],
            CaptionEvent::Sentence(rtt_core::SentenceUpdate {
                id: SentenceId(1),
                text: "First spoken sentence.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(1_000),
            })
        );
        assert_eq!(
            recorded[3],
            CaptionEvent::Status(SourceStatus::Lost {
                reason: "window closed".to_string()
            })
        );
        assert_eq!(recorded[4], CaptionEvent::Status(SourceStatus::Ready));
        assert_eq!(
            recorded[5],
            CaptionEvent::Sentence(rtt_core::SentenceUpdate {
                id: SentenceId(2),
                text: "Second spoken sentence.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(1_000),
            })
        );
        assert_eq!(recorded.len(), 6);
        assert!(*disconnects.lock().unwrap() >= 2);
    }

    #[test]
    fn unavailable_stops_immediately_without_retrying() {
        let disconnects = Arc::new(Mutex::new(0u32));
        let backend = ScriptedBackend {
            connects: VecDeque::from([Err(ConnectError::Unavailable("missing exe".to_string()))]),
            reads: VecDeque::new(),
            disconnects,
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            reconnect_backoff: vec![Duration::from_secs(30)],
            ..LiveCaptionsConfig::default()
        };
        let clock = Arc::new(ManualClock::from_millis(0));
        let source = Box::new(LiveCaptionsSource::with_backend(cfg, clock, backend));

        let events = Arc::new(Mutex::new(Vec::<CaptionEvent>::new()));
        let sink_events = Arc::clone(&events);
        let started = Instant::now();
        source.run(
            Box::new(move |ev| sink_events.lock().unwrap().push(ev)),
            StopToken::new(),
        );

        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                CaptionEvent::Status(SourceStatus::Starting),
                CaptionEvent::Status(SourceStatus::Unavailable {
                    reason: "missing exe".to_string()
                }),
            ]
        );
    }

    #[test]
    fn stop_token_exits_within_500ms_during_long_backoff() {
        let disconnects = Arc::new(Mutex::new(0u32));
        let backend = ScriptedBackend {
            connects: VecDeque::from([Err(ConnectError::Transient("temp fail".to_string()))]),
            reads: VecDeque::new(),
            disconnects,
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 50,
            reconnect_backoff: vec![Duration::from_secs(30)],
            ..LiveCaptionsConfig::default()
        };
        let clock = Arc::new(ManualClock::from_millis(0));
        let source = Box::new(LiveCaptionsSource::with_backend(cfg, clock, backend));

        let stop = StopToken::new();
        let stop_trigger = stop.clone();
        let handle = thread::spawn(move || {
            source.run(Box::new(|_| {}), stop);
        });

        thread::sleep(Duration::from_millis(60));
        let stop_requested = Instant::now();
        stop_trigger.stop();
        handle.join().unwrap();
        assert!(
            stop_requested.elapsed() < Duration::from_millis(500),
            "expected shutdown < 500ms, got {:?}",
            stop_requested.elapsed()
        );
    }

    #[test]
    fn snapshot_change_to_event_latency_under_100ms_at_50ms_poll() {
        struct TriggeredBackend {
            text: Arc<Mutex<String>>,
        }
        impl CaptionBackend for TriggeredBackend {
            fn connect(
                &mut self,
                _timeout: Duration,
                _hide: bool,
                _stop: &StopToken,
            ) -> Result<ConnectedSnapshot, ConnectError> {
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                })
            }
            fn read_text(&mut self) -> Result<String, String> {
                Ok(self.text.lock().unwrap().clone())
            }
            fn disconnect(&mut self) {}
        }

        let shared_text = Arc::new(Mutex::new(String::new()));
        let backend = TriggeredBackend {
            text: Arc::clone(&shared_text),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 50,
            baseline_settle_timeout: Duration::ZERO,
            ..LiveCaptionsConfig::default()
        };
        let clock = Arc::new(ManualClock::from_millis(5_000));
        let source = Box::new(LiveCaptionsSource::with_backend(cfg, clock, backend));

        let ready_flag = Arc::new(Mutex::new(false));
        let ready_sink = Arc::clone(&ready_flag);
        let received_at = Arc::new(Mutex::new(None::<Instant>));
        let received_sink = Arc::clone(&received_at);
        let stop = StopToken::new();
        let stop_sink = stop.clone();

        let handle = thread::spawn(move || {
            source.run(
                Box::new(move |ev| match ev {
                    CaptionEvent::Status(SourceStatus::Ready) => {
                        *ready_sink.lock().unwrap() = true;
                    }
                    CaptionEvent::Sentence(_) => {
                        *received_sink.lock().unwrap() = Some(Instant::now());
                        stop_sink.stop();
                    }
                    _ => {}
                }),
                stop,
            );
        });

        while !*ready_flag.lock().unwrap() {
            thread::sleep(Duration::from_millis(5));
        }

        let changed_at = Instant::now();
        *shared_text.lock().unwrap() = "Latency check sentence.".to_string();
        handle.join().unwrap();

        let emitted_at = received_at.lock().unwrap().expect("sentence emitted");
        let latency = emitted_at.saturating_duration_since(changed_at);
        assert!(
            latency <= Duration::from_millis(100),
            "A1.4 violated: snapshot->event latency was {latency:?} (> 100ms)"
        );
    }

    #[test]
    fn trailing_sentence_closes_after_settle_on_unchanged_polls() {
        struct ConstantTextBackend {
            text: String,
        }
        impl CaptionBackend for ConstantTextBackend {
            fn connect(
                &mut self,
                _timeout: Duration,
                _hide: bool,
                _stop: &StopToken,
            ) -> Result<ConnectedSnapshot, ConnectError> {
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                })
            }
            fn read_text(&mut self) -> Result<String, String> {
                Ok(self.text.clone())
            }
            fn disconnect(&mut self) {}
        }

        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 50,
            baseline_settle_timeout: Duration::ZERO,
            close_settle_ms: CLOSE_SETTLE_MS,
            ..LiveCaptionsConfig::default()
        };
        let source = Box::new(LiveCaptionsSource::with_backend(
            cfg,
            Arc::new(SystemClock),
            ConstantTextBackend {
                text: "Settling trailing sentence.".to_string(),
            },
        ));

        let events = Arc::new(Mutex::new(Vec::<(Instant, CaptionEvent)>::new()));
        let sink_events = Arc::clone(&events);
        let stop = StopToken::new();
        let stop_on_closed = stop.clone();

        source.run(
            Box::new(move |ev| {
                let done = matches!(
                    &ev,
                    CaptionEvent::Sentence(u) if u.phase == Phase::Closed
                );
                sink_events.lock().unwrap().push((Instant::now(), ev));
                if done {
                    stop_on_closed.stop();
                }
            }),
            stop,
        );

        let recorded = events.lock().unwrap();
        let sentence_events: Vec<(Instant, &rtt_core::SentenceUpdate)> = recorded
            .iter()
            .filter_map(|(t, ev)| match ev {
                CaptionEvent::Sentence(u) => Some((*t, u)),
                _ => None,
            })
            .collect();
        assert_eq!(sentence_events.len(), 2);
        assert_eq!(sentence_events[0].1.phase, Phase::Open);
        assert_eq!(sentence_events[1].1.phase, Phase::Closed);
        let settle_dt = sentence_events[1]
            .0
            .saturating_duration_since(sentence_events[0].0);
        assert!(
            settle_dt >= Duration::from_millis(380) && settle_dt <= Duration::from_millis(600),
            "expected trailing close settle ~400-500ms, got {settle_dt:?}"
        );
    }

    #[test]
    fn backoff_schedule_clamps_at_30s() {
        let schedule: Vec<Duration> = RECONNECT_BACKOFF_SECS
            .iter()
            .map(|&s| Duration::from_secs(s))
            .collect();
        let mut idx = 0;
        assert_eq!(
            next_backoff_delay(&schedule, &mut idx),
            Duration::from_secs(2)
        );
        assert_eq!(
            next_backoff_delay(&schedule, &mut idx),
            Duration::from_secs(5)
        );
        assert_eq!(
            next_backoff_delay(&schedule, &mut idx),
            Duration::from_secs(10)
        );
        assert_eq!(
            next_backoff_delay(&schedule, &mut idx),
            Duration::from_secs(30)
        );
        assert_eq!(
            next_backoff_delay(&schedule, &mut idx),
            Duration::from_secs(30)
        );
    }
}

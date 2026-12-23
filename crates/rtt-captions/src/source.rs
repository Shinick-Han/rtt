//! [`rtt_core::CaptionSource`] implementation backed by Windows Live Captions (T1.6).

use std::sync::Arc;
use std::time::{Duration, Instant};

use log::{debug, info, warn};
use rtt_core::{
    CaptionEvent, CaptionLocale, CaptionSink, CaptionSource, Clock, Config, SourceStatus,
    StopToken, SystemClock,
};
use rtt_session_core::{
    CaptionLocaleState, CaptionLocaleSwitch, MicCaptionsState, MicCaptionsSwitch,
};

use crate::controller::{ControllerError, LiveCaptionsController};
pub use crate::locale_reg::installed_caption_locales;
use crate::locale_reg::{current_caption_locale_with, CaptionRegistry, Win32CaptionRegistry};
use crate::segmenter::{Segmenter, CLOSE_SETTLE_MS};
use crate::uia::{sleep_with_stop, UiaCaptionReader, UiaError};

/// Reconnect backoff schedule in seconds after `SourceStatus::Lost` (section 7.1).
pub const RECONNECT_BACKOFF_SECS: &[u64] = &[2, 5, 10, 30];

/// Maximum wait for Live Captions to restart after switching recognition language (C-L4, LF-C3).
pub const LOCALE_SWITCH_TIMEOUT: Duration = Duration::from_secs(20);

const STOP_POLL_SLICE: Duration = Duration::from_millis(50);
const MIC_RETRY_DELAY: Duration = Duration::from_secs(30);
const LOCALE_RETRY_SLICE: Duration = Duration::from_millis(50);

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

    fn close_for_locale_switch(&mut self) -> bool {
        self.disconnect();
        true
    }

    fn include_microphone(&self) -> Result<bool, String> {
        Err("microphone option unsupported by backend".to_string())
    }

    fn set_include_microphone(&mut self, _on: bool) -> Result<(), String> {
        Err("microphone option unsupported by backend".to_string())
    }

    fn set_include_microphone_returning_prev(&mut self, on: bool) -> Result<bool, String> {
        let prev = self.include_microphone()?;
        if prev != on {
            self.set_include_microphone(on)?;
        }
        Ok(prev)
    }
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
        if hide {
            controller.stealth_hide();
        }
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
            .wait_for_first_read_inner(hwnd, remaining, stop, hide)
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

    fn close_for_locale_switch(&mut self) -> bool {
        let Some(controller) = self.controller.as_mut() else {
            if let Some(reader) = self.reader.as_mut() {
                reader.invalidate_cache();
            }
            return true;
        };
        if controller.close_for_restart() {
            self.controller = None;
            if let Some(reader) = self.reader.as_mut() {
                reader.invalidate_cache();
            }
            true
        } else {
            false
        }
    }

    fn include_microphone(&self) -> Result<bool, String> {
        let controller = self
            .controller
            .as_ref()
            .ok_or_else(|| "Live Captions controller not connected".to_string())?;
        controller.include_microphone().map_err(|e| e.to_string())
    }

    fn set_include_microphone(&mut self, on: bool) -> Result<(), String> {
        let controller = self
            .controller
            .as_mut()
            .ok_or_else(|| "Live Captions controller not connected".to_string())?;
        controller
            .set_include_microphone(on)
            .map_err(|e| e.to_string())
    }

    fn set_include_microphone_returning_prev(&mut self, on: bool) -> Result<bool, String> {
        let controller = self
            .controller
            .as_mut()
            .ok_or_else(|| "Live Captions controller not connected".to_string())?;
        controller
            .set_include_microphone_returning_prev(on)
            .map_err(|e| e.to_string())
    }
}

/// Manages Live Captions' "Include microphone audio" option lifecycle on the source thread
/// (CAP-2, CAP-3, CAP-4, CAP-5).
struct MicOptionSync {
    switch: Arc<MicCaptionsSwitch>,
    /// Original setting read before our first change (`None` = settings never touched, CAP-5).
    original_value: Option<bool>,
    applied_on: bool,
    last_desired: bool,
    retry_at: Option<Instant>,
    retried_after_failure: bool,
    retry_interval: Duration,
}

impl MicOptionSync {
    fn new(switch: Arc<MicCaptionsSwitch>, retry_interval: Duration) -> Self {
        Self {
            switch,
            original_value: None,
            applied_on: false,
            last_desired: false,
            retry_at: None,
            retried_after_failure: false,
            retry_interval,
        }
    }

    /// Called immediately after initial connect or reconnect/relaunch (CAP-2).
    fn on_connected(&mut self, backend: &mut dyn CaptionBackend) {
        self.applied_on = false;
        self.retry_at = None;
        self.retried_after_failure = false;

        let desired = self.switch.desired();
        self.last_desired = desired;
        if desired {
            self.apply_enable(backend);
        }
    }

    /// Called on every steady-state poll tick to observe `desired` changes and CAP-4 retry.
    fn on_poll(&mut self, backend: &mut dyn CaptionBackend) {
        let desired = self.switch.desired();
        if desired != self.last_desired {
            self.last_desired = desired;
            self.retry_at = None;
            self.retried_after_failure = false;
            if desired {
                self.apply_enable(backend);
            } else {
                self.restore_and_mark_off(backend);
            }
            return;
        }

        // CAP-4: Single retry 30 seconds after a failed enable while still desired.
        if desired && !self.applied_on && !self.retried_after_failure {
            if let Some(due) = self.retry_at {
                if Instant::now() >= due {
                    self.retried_after_failure = true;
                    self.retry_at = None;
                    self.apply_enable(backend);
                }
            }
        }
    }

    /// Called on connection loss before disconnect; clears applied flag so reconnect re-applies.
    fn on_disconnected(&mut self) {
        self.applied_on = false;
        self.retry_at = None;
        self.retried_after_failure = false;
        if self.switch.desired() {
            self.switch.set_state(MicCaptionsState::Pending);
        }
    }

    /// Called when the caption source stops cleanly (CAP-3): restores original setting if changed.
    fn on_shutdown(&mut self, backend: &mut dyn CaptionBackend) {
        if let Some(orig) = self.original_value {
            if self.applied_on && !orig {
                if let Err(err) = backend.set_include_microphone(false) {
                    warn!("failed to restore Live Captions microphone option on stop: {err}");
                }
            }
            self.applied_on = false;
        }
        if !self.switch.desired() {
            self.switch.set_state(MicCaptionsState::Off);
        }
    }

    fn apply_enable(&mut self, backend: &mut dyn CaptionBackend) {
        self.switch.set_state(MicCaptionsState::Pending);

        let res = if self.original_value.is_none() {
            backend
                .set_include_microphone_returning_prev(true)
                .map(|orig| {
                    self.original_value = Some(orig);
                })
        } else {
            backend.set_include_microphone(true)
        };

        match res {
            Ok(()) => {
                self.applied_on = true;
                self.switch.set_state(MicCaptionsState::On);
            }
            Err(reason) => {
                warn!("failed to enable Live Captions microphone option: {reason}");
                self.applied_on = false;
                self.switch.set_state(MicCaptionsState::Failed(reason));
                if !self.retried_after_failure {
                    self.retry_at = Some(Instant::now() + self.retry_interval);
                }
            }
        }
    }

    fn restore_and_mark_off(&mut self, backend: &mut dyn CaptionBackend) {
        if let Some(orig) = self.original_value {
            if self.applied_on && !orig {
                if let Err(err) = backend.set_include_microphone(false) {
                    warn!("failed to restore Live Captions microphone option: {err}");
                }
            }
            self.applied_on = false;
        }
        self.switch.set_state(MicCaptionsState::Off);
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingLocaleSwitch {
    to: CaptionLocale,
    deadline: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalePollAction {
    None,
    RestartForSwitch,
}

/// Manages Live Captions' recognition locale lifecycle on the source thread (C-L4..C-L7, LF-C2, LF-C3).
struct LocaleSwitchSync {
    switch: Arc<CaptionLocaleSwitch>,
    registry: Arc<dyn CaptionRegistry>,
    timeout: Duration,
    active_locale: Option<CaptionLocale>,
    failed_to: Option<CaptionLocale>,
    pending: Option<PendingLocaleSwitch>,
}

impl LocaleSwitchSync {
    fn new(
        switch: Arc<CaptionLocaleSwitch>,
        registry: Arc<dyn CaptionRegistry>,
        timeout: Duration,
    ) -> Self {
        Self {
            switch,
            registry,
            timeout,
            active_locale: None,
            failed_to: None,
            pending: None,
        }
    }

    fn is_switching(&self) -> bool {
        self.pending.is_some()
    }

    /// Checks whether a pending locale-switch restart has exceeded its timeout.
    ///
    /// Returns the remaining duration if still within deadline, or `None` if no switch is pending
    /// (including when it just timed out and transitioned to [`CaptionLocaleState::Failed`]).
    fn check_pending_remaining(&mut self) -> Option<Duration> {
        let ps = self.pending?;
        let remaining = ps.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            self.pending = None;
            self.failed_to = Some(ps.to);
            self.switch.set_state(CaptionLocaleState::Failed {
                to: ps.to,
                reason: "Live Captions restart timed out".to_string(),
            });
            None
        } else {
            Some(remaining)
        }
    }

    fn on_connect_unavailable(&mut self, reason: &str) {
        if let Some(ps) = self.pending.take() {
            self.failed_to = Some(ps.to);
            self.switch.set_state(CaptionLocaleState::Failed {
                to: ps.to,
                reason: reason.to_string(),
            });
        }
    }

    /// Called right after `backend.connect(...)` and startup baseline settle succeed (C-L4, LF-C3).
    fn on_connected(&mut self) {
        let current = current_caption_locale_with(self.registry.as_ref());
        self.active_locale = current;

        if let Some(ps) = self.pending.take() {
            if Instant::now() > ps.deadline {
                self.failed_to = Some(ps.to);
                self.switch.set_state(CaptionLocaleState::Failed {
                    to: ps.to,
                    reason: "Live Captions restart timed out".to_string(),
                });
            } else if current == Some(ps.to) {
                self.failed_to = None;
                self.switch.set_state(CaptionLocaleState::Set(ps.to));
            } else {
                self.failed_to = Some(ps.to);
                self.switch.set_state(CaptionLocaleState::Failed {
                    to: ps.to,
                    reason: "Language change did not persist in the registry".to_string(),
                });
            }
            return;
        }

        if let Some(failed) = self.failed_to {
            if current != Some(failed) {
                return;
            }
            self.failed_to = None;
        }

        match current {
            Some(loc) => self.switch.set_state(CaptionLocaleState::Set(loc)),
            None => self.switch.set_state(CaptionLocaleState::Unknown),
        }
    }

    /// Called on each steady-state poll tick to observe desired locale changes (C-L4, LF-C2, LF-C3).
    fn on_poll(
        &mut self,
        backend: &mut dyn CaptionBackend,
        mic_sync: &mut Option<MicOptionSync>,
    ) -> LocalePollAction {
        let Some(to) = self.switch.take_desired() else {
            return LocalePollAction::None;
        };
        let needs_retry = matches!(
            self.switch.state(),
            CaptionLocaleState::Failed { .. } | CaptionLocaleState::NeedsRestart { .. }
        );
        self.failed_to = None;
        if self.active_locale == Some(to) && !needs_retry {
            self.switch.set_state(CaptionLocaleState::Set(to));
            return LocalePollAction::None;
        }

        self.switch.set_state(CaptionLocaleState::Applying { to });
        // C-L4 / LF-C2: Live Captions may rewrite its own value on exit; close BEFORE writing registry.
        let closed = backend.close_for_locale_switch();
        if closed {
            if let Some(ref mut sync) = mic_sync {
                sync.on_disconnected();
            }
        }
        match self.registry.write_caption_language(to.tag()) {
            Ok(()) if closed => {
                self.pending = Some(PendingLocaleSwitch {
                    to,
                    deadline: Instant::now() + self.timeout,
                });
                LocalePollAction::RestartForSwitch
            }
            Ok(()) => {
                self.switch
                    .set_state(CaptionLocaleState::NeedsRestart { to });
                LocalePollAction::None
            }
            Err(err) => {
                warn!(
                    "failed to write CaptionLanguage registry value for {}: {err}",
                    to.tag()
                );
                self.failed_to = Some(to);
                self.switch.set_state(CaptionLocaleState::Failed {
                    to,
                    reason: format!("Could not write to the registry: {err}"),
                });
                if closed {
                    LocalePollAction::RestartForSwitch
                } else {
                    LocalePollAction::None
                }
            }
        }
    }
}

/// Live Captions [`CaptionSource`] combining window control, UIA reading, and segmentation.
pub struct LiveCaptionsSource {
    config: LiveCaptionsConfig,
    clock: Arc<dyn Clock>,
    backend_factory: Box<dyn BackendFactory>,
    mic_switch: Option<Arc<MicCaptionsSwitch>>,
    locale_switch: Option<Arc<CaptionLocaleSwitch>>,
    registry: Arc<dyn CaptionRegistry>,
    mic_retry_interval: Duration,
    locale_switch_timeout: Duration,
}

impl LiveCaptionsSource {
    /// Creates a [`LiveCaptionsSource`] with the given configuration and the real system clock.
    #[must_use]
    pub fn new(config: LiveCaptionsConfig) -> Self {
        Self {
            config,
            clock: Arc::new(SystemClock),
            backend_factory: Box::new(Win32BackendFactory),
            mic_switch: None,
            locale_switch: None,
            registry: Arc::new(Win32CaptionRegistry),
            mic_retry_interval: MIC_RETRY_DELAY,
            locale_switch_timeout: LOCALE_SWITCH_TIMEOUT,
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

    /// Attaches a shared [`MicCaptionsSwitch`] for controlling Live Captions' microphone option
    /// (CAP-2 through CAP-5). Chainable after [`Self::from_config`].
    #[must_use]
    pub fn with_mic_switch(mut self, switch: Arc<MicCaptionsSwitch>) -> Self {
        self.mic_switch = Some(switch);
        self
    }

    /// Attaches a shared [`CaptionLocaleSwitch`] for switching Live Captions' recognition
    /// language (`lang-plan` 3.4/4.4). Chainable after [`Self::from_config`].
    #[must_use]
    pub fn with_locale_switch(mut self, switch: Arc<CaptionLocaleSwitch>) -> Self {
        self.locale_switch = Some(switch);
        self
    }

    /// Overrides the [`CaptionRegistry`] backend used for reading/writing `CaptionLanguage` (C-L3).
    #[must_use]
    pub fn with_registry(mut self, registry: Arc<dyn CaptionRegistry>) -> Self {
        self.registry = registry;
        self
    }

    #[cfg(test)]
    fn with_mic_retry_interval(mut self, retry_interval: Duration) -> Self {
        self.mic_retry_interval = retry_interval;
        self
    }

    #[cfg(test)]
    fn with_locale_switch_timeout(mut self, timeout: Duration) -> Self {
        self.locale_switch_timeout = timeout;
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
            mic_switch: None,
            locale_switch: None,
            registry: Arc::new(Win32CaptionRegistry),
            mic_retry_interval: MIC_RETRY_DELAY,
            locale_switch_timeout: LOCALE_SWITCH_TIMEOUT,
        }
    }
}

impl CaptionSource for LiveCaptionsSource {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        let Self {
            config,
            clock,
            backend_factory,
            mic_switch,
            locale_switch,
            registry,
            mic_retry_interval,
            locale_switch_timeout,
        } = *self;
        let mut backend = backend_factory.create();
        let mut mic_sync = mic_switch.map(|sw| MicOptionSync::new(sw, mic_retry_interval));
        let mut locale_sync =
            locale_switch.map(|sw| LocaleSwitchSync::new(sw, registry, locale_switch_timeout));

        sink(CaptionEvent::Status(SourceStatus::Starting));

        let mut segmenter = Segmenter::new().with_close_settle_ms(config.close_settle_ms);
        let mut backoff_idx = 0usize;
        let mut ever_connected = false;
        let poll_interval = Duration::from_millis(config.poll_interval_ms.max(1));

        while !stop.is_stopped() {
            let connect_timeout = match locale_sync
                .as_mut()
                .and_then(LocaleSwitchSync::check_pending_remaining)
            {
                Some(rem) => config.startup_timeout.min(rem),
                None => config.startup_timeout,
            };

            let mut immediate_reconnect = false;
            match backend.connect(connect_timeout, config.hide_live_captions, &stop) {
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

                    // C-L4: Record applied locale state on connect / locale-switch reconnect.
                    if let Some(ref mut lsync) = locale_sync {
                        lsync.on_connected();
                    }

                    info!(
                        "LiveCaptionsSource ready (launched_by_us={}, baseline_len={})",
                        connected.launched_by_us,
                        baseline_text.len()
                    );
                    sink(CaptionEvent::Status(SourceStatus::Ready));

                    // CAP-2 / C-L6: Apply requested microphone option right after connect / reconnect.
                    if let Some(ref mut sync) = mic_sync {
                        sync.on_connected(backend.as_mut());
                    }

                    // Steady-state polling loop.
                    let mut next_tick = Instant::now();
                    while !stop.is_stopped() {
                        if let Some(ref mut lsync) = locale_sync {
                            if lsync.on_poll(backend.as_mut(), &mut mic_sync)
                                == LocalePollAction::RestartForSwitch
                            {
                                immediate_reconnect = true;
                                break;
                            }
                        }
                        if let Some(ref mut sync) = mic_sync {
                            sync.on_poll(backend.as_mut());
                        }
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
                                if let Some(ref mut sync) = mic_sync {
                                    sync.on_disconnected();
                                }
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
                    if let Some(ref mut lsync) = locale_sync {
                        lsync.on_connect_unavailable(&reason);
                    }
                    sink(CaptionEvent::Status(SourceStatus::Unavailable { reason }));
                    break;
                }
                Err(ConnectError::Stopped) => {
                    break;
                }
                Err(ConnectError::Transient(reason)) => {
                    warn!("Live Captions connection attempt failed: {reason}");
                    backend.disconnect();
                    let still_switching = locale_sync
                        .as_mut()
                        .and_then(LocaleSwitchSync::check_pending_remaining);
                    if let Some(rem) = still_switching {
                        sleep_with_stop(LOCALE_RETRY_SLICE.min(rem), &stop);
                        immediate_reconnect = true;
                    } else {
                        sink(CaptionEvent::Status(SourceStatus::Lost { reason }));
                    }
                }
            }

            if stop.is_stopped() {
                break;
            }

            if immediate_reconnect
                || locale_sync
                    .as_ref()
                    .is_some_and(LocaleSwitchSync::is_switching)
            {
                continue;
            }

            let delay = next_backoff_delay(&config.reconnect_backoff, &mut backoff_idx);
            debug!("waiting {delay:?} before reconnecting to Live Captions");
            sleep_with_stop(delay, &stop);
        }

        // CAP-3: Restore original Live Captions microphone option before disconnecting.
        if let Some(ref mut sync) = mic_sync {
            sync.on_shutdown(backend.as_mut());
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

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::thread;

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
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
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
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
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

    struct MicBackendCounters {
        read_mic_calls: AtomicUsize,
        set_mic_calls: Mutex<Vec<bool>>,
        poll_reads: AtomicUsize,
        connects: AtomicUsize,
    }

    impl MicBackendCounters {
        fn new() -> Self {
            Self {
                read_mic_calls: AtomicUsize::new(0),
                set_mic_calls: Mutex::new(Vec::new()),
                poll_reads: AtomicUsize::new(0),
                connects: AtomicUsize::new(0),
            }
        }
    }

    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeMicBackend {
        counters: Arc<MicBackendCounters>,
        initial_mic: Result<bool, String>,
        set_results: VecDeque<Result<(), String>>,
        reads: VecDeque<Result<String, String>>,
        default_text: String,
    }

    impl CaptionBackend for FakeMicBackend {
        fn connect(
            &mut self,
            _timeout: Duration,
            _hide: bool,
            stop: &StopToken,
        ) -> Result<ConnectedSnapshot, ConnectError> {
            if stop.is_stopped() {
                return Err(ConnectError::Stopped);
            }
            self.counters.connects.fetch_add(1, Ordering::SeqCst);
            Ok(ConnectedSnapshot {
                initial_text: String::new(),
                launched_by_us: false,
            })
        }

        fn read_text(&mut self) -> Result<String, String> {
            self.counters.poll_reads.fetch_add(1, Ordering::SeqCst);
            if let Some(next) = self.reads.pop_front() {
                next
            } else {
                Ok(self.default_text.clone())
            }
        }

        fn disconnect(&mut self) {}

        fn include_microphone(&self) -> Result<bool, String> {
            self.counters.read_mic_calls.fetch_add(1, Ordering::SeqCst);
            self.initial_mic.clone()
        }

        fn set_include_microphone(&mut self, on: bool) -> Result<(), String> {
            self.counters.set_mic_calls.lock().unwrap().push(on);
            self.set_results.pop_front().unwrap_or(Ok(()))
        }
    }

    fn wait_for(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        pred()
    }

    #[test]
    fn cap5_never_touches_mic_setting_when_switch_absent_or_never_desired() {
        for attach_switch in [false, true] {
            let counters = Arc::new(MicBackendCounters::new());
            let backend = FakeMicBackend {
                counters: Arc::clone(&counters),
                initial_mic: Ok(false),
                set_results: VecDeque::new(),
                reads: VecDeque::new(),
                default_text: String::new(),
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                ..LiveCaptionsConfig::default()
            };
            let mut source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend);
            if attach_switch {
                source = source.with_mic_switch(Arc::new(MicCaptionsSwitch::new()));
            }
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let c_wait = Arc::clone(&counters);

            let handle = thread::spawn(move || {
                Box::new(source).run(Box::new(|_| {}), stop_clone);
            });

            assert!(wait_for(Duration::from_secs(1), || {
                c_wait.poll_reads.load(Ordering::SeqCst) >= 5
            }));
            stop.stop();
            handle.join().unwrap();

            assert_eq!(counters.read_mic_calls.load(Ordering::SeqCst), 0);
            assert!(counters.set_mic_calls.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn cap2_cap3_applies_once_avoids_redundant_sets_and_restores_on_off_and_stop() {
        // Case A: original=false -> desired=true applies once, steady polls don't repeat,
        // desired=false restores false and sets Off, re-enable + stop restores false again.
        let counters = Arc::new(MicBackendCounters::new());
        let switch = Arc::new(MicCaptionsSwitch::new());
        switch.set_desired(true);

        let backend = FakeMicBackend {
            counters: Arc::clone(&counters),
            initial_mic: Ok(false),
            set_results: VecDeque::new(),
            reads: VecDeque::new(),
            default_text: String::new(),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_mic_switch(Arc::clone(&switch));

        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(Box::new(|_| {}), stop_clone);
        });

        assert!(wait_for(Duration::from_secs(1), || {
            switch.state() == MicCaptionsState::On
                && counters.poll_reads.load(Ordering::SeqCst) >= 5
        }));
        assert_eq!(counters.read_mic_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*counters.set_mic_calls.lock().unwrap(), vec![true]);

        // Turn off -> restores false, state becomes Off.
        switch.set_desired(false);
        assert!(wait_for(Duration::from_secs(1), || {
            switch.state() == MicCaptionsState::Off
        }));
        assert_eq!(*counters.set_mic_calls.lock().unwrap(), vec![true, false]);

        // Turn back on -> sets true again; then stop source -> restores false on shutdown.
        switch.set_desired(true);
        assert!(wait_for(Duration::from_secs(1), || {
            switch.state() == MicCaptionsState::On
        }));
        assert_eq!(
            *counters.set_mic_calls.lock().unwrap(),
            vec![true, false, true]
        );

        stop.stop();
        handle.join().unwrap();
        assert_eq!(
            *counters.set_mic_calls.lock().unwrap(),
            vec![true, false, true, false]
        );

        // Case B: original=true -> never calls set(false) on off or stop.
        let counters_b = Arc::new(MicBackendCounters::new());
        let switch_b = Arc::new(MicCaptionsSwitch::new());
        switch_b.set_desired(true);
        let backend_b = FakeMicBackend {
            counters: Arc::clone(&counters_b),
            initial_mic: Ok(true),
            set_results: VecDeque::new(),
            reads: VecDeque::new(),
            default_text: String::new(),
        };
        let cfg_b = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            ..LiveCaptionsConfig::default()
        };
        let source_b = LiveCaptionsSource::with_backend(cfg_b, Arc::new(SystemClock), backend_b)
            .with_mic_switch(Arc::clone(&switch_b));
        let stop_b = StopToken::new();
        let stop_b_clone = stop_b.clone();
        let handle_b = thread::spawn(move || {
            Box::new(source_b).run(Box::new(|_| {}), stop_b_clone);
        });
        assert!(wait_for(Duration::from_secs(1), || {
            switch_b.state() == MicCaptionsState::On
        }));
        switch_b.set_desired(false);
        assert!(wait_for(Duration::from_secs(1), || {
            switch_b.state() == MicCaptionsState::Off
        }));
        stop_b.stop();
        handle_b.join().unwrap();
        assert_eq!(counters_b.read_mic_calls.load(Ordering::SeqCst), 1);
        assert!(counters_b.set_mic_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn cap2_reapplies_mic_option_after_reconnect() {
        let counters = Arc::new(MicBackendCounters::new());
        let switch = Arc::new(MicCaptionsSwitch::new());
        switch.set_desired(true);

        let backend = FakeMicBackend {
            counters: Arc::clone(&counters),
            initial_mic: Ok(false),
            set_results: VecDeque::new(),
            reads: VecDeque::from([Ok(String::new()), Err("window lost".to_string())]),
            default_text: String::new(),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            reconnect_backoff: vec![Duration::from_millis(15)],
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_mic_switch(Arc::clone(&switch));
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(Box::new(|_| {}), stop_clone);
        });

        assert!(wait_for(Duration::from_secs(2), || {
            counters.connects.load(Ordering::SeqCst) >= 2 && switch.state() == MicCaptionsState::On
        }));
        stop.stop();
        handle.join().unwrap();

        // Applied on initial connect, re-applied on reconnect, restored on shutdown.
        assert_eq!(
            *counters.set_mic_calls.lock().unwrap(),
            vec![true, true, false]
        );
    }

    #[test]
    fn cap4_failure_sets_failed_keeps_reading_captions_and_retries_once() {
        let counters = Arc::new(MicBackendCounters::new());
        let switch = Arc::new(MicCaptionsSwitch::new());
        switch.set_desired(true);

        let backend = FakeMicBackend {
            counters: Arc::clone(&counters),
            initial_mic: Ok(false),
            set_results: VecDeque::from([
                Err("toggle missing".to_string()),
                Err("still missing".to_string()),
            ]),
            reads: VecDeque::from([
                Ok("Captions still work.".to_string()),
                Ok("Captions still work.".to_string()),
            ]),
            default_text: "Captions still work.".to_string(),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_mic_switch(Arc::clone(&switch))
            .with_mic_retry_interval(Duration::from_millis(40));

        let emitted_sentences = Arc::new(AtomicUsize::new(0));
        let emitted_sink = Arc::clone(&emitted_sentences);
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(
                Box::new(move |ev| {
                    if matches!(ev, CaptionEvent::Sentence(_)) {
                        emitted_sink.fetch_add(1, Ordering::SeqCst);
                    }
                }),
                stop_clone,
            );
        });

        // Wait until first attempt + single retry have both occurred and captions were emitted.
        assert!(wait_for(Duration::from_secs(2), || {
            counters.set_mic_calls.lock().unwrap().len() >= 2
                && emitted_sentences.load(Ordering::SeqCst) >= 1
        }));

        // Wait a few more retry intervals to verify it does NOT retry more than once.
        thread::sleep(Duration::from_millis(120));
        assert_eq!(*counters.set_mic_calls.lock().unwrap(), vec![true, true]);
        assert_eq!(
            switch.state(),
            MicCaptionsState::Failed("still missing".to_string())
        );

        stop.stop();
        handle.join().unwrap();
        // Since applied_on is false, shutdown must not attempt restore.
        assert_eq!(*counters.set_mic_calls.lock().unwrap(), vec![true, true]);
    }

    struct TracingRegistry {
        current: Mutex<Option<String>>,
        fail_write: bool,
        trace: Arc<Mutex<Vec<String>>>,
        switch: Arc<CaptionLocaleSwitch>,
    }

    impl CaptionRegistry for TracingRegistry {
        fn read_caption_language(&self) -> Result<Option<String>, String> {
            Ok(self.current.lock().unwrap().clone())
        }

        fn write_caption_language(&self, tag: &str) -> Result<(), String> {
            let state = self.switch.state();
            self.trace
                .lock()
                .unwrap()
                .push(format!("write:{tag}:{state:?}"));
            if self.fail_write {
                return Err("simulated write error".to_string());
            }
            *self.current.lock().unwrap() = Some(tag.to_string());
            Ok(())
        }

        fn list_speech_package_keys(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    struct TracingLocaleBackend {
        connects: VecDeque<Result<ConnectedSnapshot, ConnectError>>,
        reads: VecDeque<Result<String, String>>,
        default_text: String,
        connect_count: Arc<AtomicUsize>,
        disconnect_count: Arc<AtomicUsize>,
        trace: Arc<Mutex<Vec<String>>>,
        switch: Arc<CaptionLocaleSwitch>,
        mic_enabled: bool,
    }

    impl CaptionBackend for TracingLocaleBackend {
        fn connect(
            &mut self,
            _timeout: Duration,
            _hide: bool,
            stop: &StopToken,
        ) -> Result<ConnectedSnapshot, ConnectError> {
            if stop.is_stopped() {
                return Err(ConnectError::Stopped);
            }
            let n = self.connect_count.fetch_add(1, Ordering::SeqCst) + 1;
            self.trace.lock().unwrap().push(format!("connect:{n}"));
            self.connects
                .pop_front()
                .unwrap_or_else(|| Err(ConnectError::Transient("no more connects".to_string())))
        }

        fn read_text(&mut self) -> Result<String, String> {
            if let Some(next) = self.reads.pop_front() {
                next
            } else {
                Ok(self.default_text.clone())
            }
        }

        fn disconnect(&mut self) {
            self.disconnect_count.fetch_add(1, Ordering::SeqCst);
            let state = self.switch.state();
            self.trace
                .lock()
                .unwrap()
                .push(format!("disconnect:{state:?}"));
        }

        fn include_microphone(&self) -> Result<bool, String> {
            Ok(self.mic_enabled)
        }

        fn set_include_microphone(&mut self, on: bool) -> Result<(), String> {
            self.mic_enabled = on;
            self.trace.lock().unwrap().push(format!("set_mic:{on}"));
            Ok(())
        }
    }

    #[test]
    fn c_t3_rtt_launched_switch_follows_applying_close_write_relaunch_set_and_reapplies_mic() {
        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let locale_switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
        let mic_switch = Arc::new(MicCaptionsSwitch::new());
        mic_switch.set_desired(true);

        let reg = Arc::new(TracingRegistry {
            current: Mutex::new(Some("en-US".to_string())),
            fail_write: false,
            trace: Arc::clone(&trace),
            switch: Arc::clone(&locale_switch),
        });
        let connect_count = Arc::new(AtomicUsize::new(0));
        let disconnect_count = Arc::new(AtomicUsize::new(0));
        let backend = TracingLocaleBackend {
            connects: VecDeque::from([
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
            ]),
            reads: VecDeque::new(),
            default_text: String::new(),
            connect_count: Arc::clone(&connect_count),
            disconnect_count: Arc::clone(&disconnect_count),
            trace: Arc::clone(&trace),
            switch: Arc::clone(&locale_switch),
            mic_enabled: false,
        };

        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            reconnect_backoff: vec![Duration::from_secs(30)],
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_mic_switch(Arc::clone(&mic_switch))
            .with_locale_switch(Arc::clone(&locale_switch))
            .with_registry(reg);

        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(Box::new(|_| {}), stop_clone);
        });

        assert!(wait_for(Duration::from_secs(2), || {
            locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
                && mic_switch.state() == MicCaptionsState::On
        }));

        locale_switch.request(CaptionLocale::KoKr);

        assert!(wait_for(Duration::from_secs(2), || {
            connect_count.load(Ordering::SeqCst) >= 2
                && locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
                && mic_switch.state() == MicCaptionsState::On
        }));

        stop.stop();
        handle.join().unwrap();

        let recorded = trace.lock().unwrap().clone();
        let disc_idx = recorded
            .iter()
            .position(|s| s == "disconnect:Applying { to: KoKr }")
            .expect("disconnect must happen while state is Applying(KoKr)");
        let write_idx = recorded
            .iter()
            .position(|s| s == "write:ko-KR:Applying { to: KoKr }")
            .expect("registry write must happen while state is Applying(KoKr)");
        let connect2_idx = recorded
            .iter()
            .position(|s| s == "connect:2")
            .expect("second connect must happen");
        let mic2_idx = recorded
            .iter()
            .enumerate()
            .skip(connect2_idx + 1)
            .find_map(|(i, s)| (s == "set_mic:true").then_some(i))
            .expect("mic option must be re-enabled after reconnect (C-L6)");

        assert!(
            disc_idx < write_idx,
            "C-L4 violated: must close BEFORE writing registry: {recorded:?}"
        );
        assert!(
            write_idx < connect2_idx,
            "C-L4 violated: must write registry BEFORE relaunching: {recorded:?}"
        );
        assert!(
            connect2_idx < mic2_idx,
            "C-L6 violated: must re-enable mic AFTER relaunch: {recorded:?}"
        );
    }

    #[test]
    fn c_t4_user_launched_switch_writes_registry_and_sets_needs_restart_without_closing() {
        // Updated for LF-C2: when an external Live Captions window refuses to close
        // (`close_for_locale_switch() == false`), registry is written, state becomes
        // `NeedsRestart`, and caption reading continues uninterrupted.
        struct RefusingCloseBackend {
            inner: TracingLocaleBackend,
        }

        impl CaptionBackend for RefusingCloseBackend {
            fn connect(
                &mut self,
                timeout: Duration,
                hide: bool,
                stop: &StopToken,
            ) -> Result<ConnectedSnapshot, ConnectError> {
                self.inner.connect(timeout, hide, stop)
            }

            fn read_text(&mut self) -> Result<String, String> {
                self.inner.read_text()
            }

            fn disconnect(&mut self) {
                self.inner.disconnect();
            }

            fn close_for_locale_switch(&mut self) -> bool {
                false
            }
        }

        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let locale_switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
        let reg = Arc::new(TracingRegistry {
            current: Mutex::new(Some("en-US".to_string())),
            fail_write: false,
            trace: Arc::clone(&trace),
            switch: Arc::clone(&locale_switch),
        });
        let connect_count = Arc::new(AtomicUsize::new(0));
        let disconnect_count = Arc::new(AtomicUsize::new(0));
        let backend = RefusingCloseBackend {
            inner: TracingLocaleBackend {
                connects: VecDeque::from([Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                })]),
                reads: VecDeque::new(),
                default_text: "Still reading captions.".to_string(),
                connect_count: Arc::clone(&connect_count),
                disconnect_count: Arc::clone(&disconnect_count),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&locale_switch),
                mic_enabled: false,
            },
        };

        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            close_settle_ms: 0,
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_locale_switch(Arc::clone(&locale_switch))
            .with_registry(Arc::clone(&reg) as Arc<dyn CaptionRegistry>);

        let sentences = Arc::new(AtomicUsize::new(0));
        let sentences_sink = Arc::clone(&sentences);
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(
                Box::new(move |ev| {
                    if matches!(ev, CaptionEvent::Sentence(_)) {
                        sentences_sink.fetch_add(1, Ordering::SeqCst);
                    }
                }),
                stop_clone,
            );
        });

        assert!(wait_for(Duration::from_secs(2), || {
            locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
        }));

        locale_switch.request(CaptionLocale::KoKr);

        assert!(wait_for(Duration::from_secs(2), || {
            locale_switch.state()
                == CaptionLocaleState::NeedsRestart {
                    to: CaptionLocale::KoKr,
                }
        }));
        assert_eq!(disconnect_count.load(Ordering::SeqCst), 0);
        assert_eq!(connect_count.load(Ordering::SeqCst), 1);
        assert_eq!(reg.current.lock().unwrap().as_deref(), Some("ko-KR"));
        assert!(wait_for(Duration::from_secs(1), || {
            sentences.load(Ordering::SeqCst) >= 1
        }));

        stop.stop();
        handle.join().unwrap();
    }

    #[test]
    fn c_t5_write_failure_and_timeout_transition_to_failed() {
        // Subcase A: registry write failure sets Failed and preserves it across reconnect.
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let locale_switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(TracingRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_write: true,
                trace: Arc::clone(&trace),
                switch: Arc::clone(&locale_switch),
            });
            let connect_count = Arc::new(AtomicUsize::new(0));
            let disconnect_count = Arc::new(AtomicUsize::new(0));
            let backend = TracingLocaleBackend {
                connects: VecDeque::from([
                    Ok(ConnectedSnapshot {
                        initial_text: String::new(),
                        launched_by_us: true,
                    }),
                    Ok(ConnectedSnapshot {
                        initial_text: String::new(),
                        launched_by_us: true,
                    }),
                ]),
                reads: VecDeque::new(),
                default_text: String::new(),
                connect_count: Arc::clone(&connect_count),
                disconnect_count,
                trace,
                switch: Arc::clone(&locale_switch),
                mic_enabled: false,
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&locale_switch))
                .with_registry(reg);
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || {
                Box::new(source).run(Box::new(|_| {}), stop_clone);
            });

            assert!(wait_for(Duration::from_secs(2), || {
                locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            locale_switch.request(CaptionLocale::KoKr);

            assert!(wait_for(Duration::from_secs(2), || {
                connect_count.load(Ordering::SeqCst) >= 2
                    && matches!(
                        locale_switch.state(),
                        CaptionLocaleState::Failed {
                            to: CaptionLocale::KoKr,
                            ..
                        }
                    )
            }));
            stop.stop();
            handle.join().unwrap();
        }

        // Subcase B: reconnect timeout (> locale_switch_timeout) sets Failed.
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let locale_switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(TracingRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_write: false,
                trace: Arc::clone(&trace),
                switch: Arc::clone(&locale_switch),
            });
            let backend = TracingLocaleBackend {
                connects: VecDeque::from([Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                })]),
                reads: VecDeque::new(),
                default_text: String::new(),
                connect_count: Arc::new(AtomicUsize::new(0)),
                disconnect_count: Arc::new(AtomicUsize::new(0)),
                trace,
                switch: Arc::clone(&locale_switch),
                mic_enabled: false,
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                reconnect_backoff: vec![Duration::from_millis(20)],
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&locale_switch))
                .with_registry(reg)
                .with_locale_switch_timeout(Duration::from_millis(80));
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || {
                Box::new(source).run(Box::new(|_| {}), stop_clone);
            });

            assert!(wait_for(Duration::from_secs(2), || {
                locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            locale_switch.request(CaptionLocale::KoKr);

            assert!(wait_for(Duration::from_secs(2), || {
                matches!(
                    locale_switch.state(),
                    CaptionLocaleState::Failed {
                        to: CaptionLocale::KoKr,
                        ..
                    }
                )
            }));
            stop.stop();
            handle.join().unwrap();
        }
    }

    #[test]
    fn c_t6_restart_baseline_suppresses_leftover_line_after_locale_switch() {
        struct SwitchBaselineBackend {
            connects: VecDeque<Result<ConnectedSnapshot, ConnectError>>,
            phase: usize,
            reads_by_phase: [VecDeque<String>; 2],
            connect_count: Arc<AtomicUsize>,
        }

        impl CaptionBackend for SwitchBaselineBackend {
            fn connect(
                &mut self,
                _timeout: Duration,
                _hide: bool,
                stop: &StopToken,
            ) -> Result<ConnectedSnapshot, ConnectError> {
                if stop.is_stopped() {
                    return Err(ConnectError::Stopped);
                }
                let n = self.connect_count.fetch_add(1, Ordering::SeqCst);
                self.phase = n.min(1);
                self.connects
                    .pop_front()
                    .unwrap_or(Err(ConnectError::Stopped))
            }

            fn read_text(&mut self) -> Result<String, String> {
                let q = &mut self.reads_by_phase[self.phase];
                if q.len() > 1 {
                    Ok(q.pop_front().unwrap())
                } else {
                    Ok(q.front().cloned().unwrap_or_default())
                }
            }

            fn disconnect(&mut self) {}
        }

        let locale_switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
        let trace = Arc::new(Mutex::new(Vec::new()));
        let reg = Arc::new(TracingRegistry {
            current: Mutex::new(Some("en-US".to_string())),
            fail_write: false,
            trace,
            switch: Arc::clone(&locale_switch),
        });
        let connect_count = Arc::new(AtomicUsize::new(0));
        let backend = SwitchBaselineBackend {
            connects: VecDeque::from([
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
                Ok(ConnectedSnapshot {
                    initial_text: "Previous line before switch.".to_string(),
                    launched_by_us: true,
                }),
            ]),
            phase: 0,
            reads_by_phase: [
                VecDeque::from(["Previous line before switch.".to_string()]),
                VecDeque::from([
                    "Previous line before switch.".to_string(),
                    "Previous line before switch. Brand new line after switch.".to_string(),
                ]),
            ],
            connect_count: Arc::clone(&connect_count),
        };

        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            close_settle_ms: 0,
            ..LiveCaptionsConfig::default()
        };
        let source =
            LiveCaptionsSource::with_backend(cfg, Arc::new(ManualClock::from_millis(100)), backend)
                .with_locale_switch(Arc::clone(&locale_switch))
                .with_registry(reg);

        let emitted = Arc::new(Mutex::new(Vec::<rtt_core::SentenceUpdate>::new()));
        let emitted_sink = Arc::clone(&emitted);
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            Box::new(source).run(
                Box::new(move |ev| {
                    if let CaptionEvent::Sentence(u) = ev {
                        emitted_sink.lock().unwrap().push(u);
                    }
                }),
                stop_clone,
            );
        });

        assert!(wait_for(Duration::from_secs(2), || {
            !emitted.lock().unwrap().is_empty()
                && locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
        }));

        locale_switch.request(CaptionLocale::KoKr);

        assert!(wait_for(Duration::from_secs(2), || {
            connect_count.load(Ordering::SeqCst) >= 2
                && locale_switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
                && emitted.lock().unwrap().len() >= 2
        }));

        stop.stop();
        handle.join().unwrap();

        let texts: Vec<String> = emitted
            .lock()
            .unwrap()
            .iter()
            .map(|u| u.text.clone())
            .collect();
        assert_eq!(
            texts,
            vec![
                "Previous line before switch.".to_string(),
                "Brand new line after switch.".to_string(),
            ]
        );
    }

    struct DynamicRegistry {
        current: Mutex<Option<String>>,
        fail_writes: Mutex<VecDeque<bool>>,
        trace: Arc<Mutex<Vec<String>>>,
        switch: Arc<CaptionLocaleSwitch>,
    }

    impl CaptionRegistry for DynamicRegistry {
        fn read_caption_language(&self) -> Result<Option<String>, String> {
            Ok(self.current.lock().unwrap().clone())
        }

        fn write_caption_language(&self, tag: &str) -> Result<(), String> {
            let state = self.switch.state();
            self.trace
                .lock()
                .unwrap()
                .push(format!("write:{tag}:{state:?}"));
            if self
                .fail_writes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(false)
            {
                return Err("simulated write error".to_string());
            }
            *self.current.lock().unwrap() = Some(tag.to_string());
            Ok(())
        }

        fn list_speech_package_keys(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    struct DynamicLocaleBackend {
        connects: Arc<Mutex<VecDeque<Result<ConnectedSnapshot, ConnectError>>>>,
        close_results: Arc<Mutex<VecDeque<bool>>>,
        default_text: String,
        connect_count: Arc<AtomicUsize>,
        trace: Arc<Mutex<Vec<String>>>,
        switch: Arc<CaptionLocaleSwitch>,
    }

    impl CaptionBackend for DynamicLocaleBackend {
        fn connect(
            &mut self,
            _timeout: Duration,
            _hide: bool,
            stop: &StopToken,
        ) -> Result<ConnectedSnapshot, ConnectError> {
            if stop.is_stopped() {
                return Err(ConnectError::Stopped);
            }
            let n = self.connect_count.fetch_add(1, Ordering::SeqCst) + 1;
            self.trace.lock().unwrap().push(format!("connect:{n}"));
            self.connects
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(ConnectError::Transient("no more connects".to_string())))
        }

        fn read_text(&mut self) -> Result<String, String> {
            Ok(self.default_text.clone())
        }

        fn disconnect(&mut self) {
            let state = self.switch.state();
            self.trace
                .lock()
                .unwrap()
                .push(format!("disconnect:{state:?}"));
        }

        fn close_for_locale_switch(&mut self) -> bool {
            let ok = self
                .close_results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(true);
            let state = self.switch.state();
            self.trace
                .lock()
                .unwrap()
                .push(format!("close:{ok}:{state:?}"));
            if ok {
                self.disconnect();
            }
            ok
        }
    }

    #[test]
    fn lf_t2_user_launched_switch_restarts_on_close_and_falls_back_to_needs_restart_on_failure() {
        // Subcase A: launched_by_us == false, close succeeds -> Applying -> close -> write -> reconnect -> Set.
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(DynamicRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_writes: Mutex::new(VecDeque::new()),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            });
            let connect_count = Arc::new(AtomicUsize::new(0));
            let backend = DynamicLocaleBackend {
                connects: Arc::new(Mutex::new(VecDeque::from([
                    Ok(ConnectedSnapshot {
                        initial_text: String::new(),
                        launched_by_us: false,
                    }),
                    Ok(ConnectedSnapshot {
                        initial_text: String::new(),
                        launched_by_us: true,
                    }),
                ]))),
                close_results: Arc::new(Mutex::new(VecDeque::from([true]))),
                default_text: String::new(),
                connect_count: Arc::clone(&connect_count),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&switch))
                .with_registry(reg);
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || Box::new(source).run(Box::new(|_| {}), stop_clone));

            assert!(wait_for(Duration::from_secs(2), || {
                switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                connect_count.load(Ordering::SeqCst) >= 2
                    && switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
            }));
            stop.stop();
            handle.join().unwrap();

            let recorded = trace.lock().unwrap().clone();
            let close_idx = recorded
                .iter()
                .position(|s| s == "close:true:Applying { to: KoKr }")
                .expect("close while Applying");
            let write_idx = recorded
                .iter()
                .position(|s| s == "write:ko-KR:Applying { to: KoKr }")
                .expect("write while Applying");
            let connect2_idx = recorded
                .iter()
                .position(|s| s == "connect:2")
                .expect("reconnect after close");
            assert!(close_idx < write_idx && write_idx < connect2_idx);
        }

        // Subcase B: launched_by_us == false, close fails -> writes registry, sets NeedsRestart, keeps reading.
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(DynamicRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_writes: Mutex::new(VecDeque::new()),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            });
            let connect_count = Arc::new(AtomicUsize::new(0));
            let backend = DynamicLocaleBackend {
                connects: Arc::new(Mutex::new(VecDeque::from([Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                })]))),
                close_results: Arc::new(Mutex::new(VecDeque::from([false]))),
                default_text: "Still alive.".to_string(),
                connect_count: Arc::clone(&connect_count),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                close_settle_ms: 0,
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&switch))
                .with_registry(Arc::clone(&reg) as Arc<dyn CaptionRegistry>);
            let sentences = Arc::new(AtomicUsize::new(0));
            let sentences_sink = Arc::clone(&sentences);
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || {
                Box::new(source).run(
                    Box::new(move |ev| {
                        if matches!(ev, CaptionEvent::Sentence(_)) {
                            sentences_sink.fetch_add(1, Ordering::SeqCst);
                        }
                    }),
                    stop_clone,
                );
            });

            assert!(wait_for(Duration::from_secs(2), || {
                switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                switch.state()
                    == CaptionLocaleState::NeedsRestart {
                        to: CaptionLocale::KoKr,
                    }
            }));
            assert_eq!(connect_count.load(Ordering::SeqCst), 1);
            assert_eq!(reg.current.lock().unwrap().as_deref(), Some("ko-KR"));
            assert!(wait_for(Duration::from_secs(1), || {
                sentences.load(Ordering::SeqCst) >= 1
            }));
            stop.stop();
            handle.join().unwrap();
        }
    }

    #[test]
    fn lf_t3_late_reconnect_recovers_failed_when_registry_matches_and_preserves_when_mismatched() {
        assert_eq!(LOCALE_SWITCH_TIMEOUT, Duration::from_secs(20));

        // After timeout (Failed { to: KoKr }), a late reconnect with registry == "ko-KR" recovers to Set(KoKr).
        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
        let reg = Arc::new(DynamicRegistry {
            current: Mutex::new(Some("en-US".to_string())),
            fail_writes: Mutex::new(VecDeque::new()),
            trace: Arc::clone(&trace),
            switch: Arc::clone(&switch),
        });
        let connects = Arc::new(Mutex::new(VecDeque::from([Ok(ConnectedSnapshot {
            initial_text: String::new(),
            launched_by_us: true,
        })])));
        let connect_count = Arc::new(AtomicUsize::new(0));
        let backend = DynamicLocaleBackend {
            connects: Arc::clone(&connects),
            close_results: Arc::new(Mutex::new(VecDeque::new())),
            default_text: String::new(),
            connect_count: Arc::clone(&connect_count),
            trace: Arc::clone(&trace),
            switch: Arc::clone(&switch),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            reconnect_backoff: vec![Duration::from_millis(20)],
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_locale_switch(Arc::clone(&switch))
            .with_registry(reg)
            .with_locale_switch_timeout(Duration::from_millis(60));
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || Box::new(source).run(Box::new(|_| {}), stop_clone));

        assert!(wait_for(Duration::from_secs(2), || {
            switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
        }));
        switch.request(CaptionLocale::KoKr);
        assert!(wait_for(Duration::from_secs(2), || {
            matches!(
                switch.state(),
                CaptionLocaleState::Failed {
                    to: CaptionLocale::KoKr,
                    ..
                }
            )
        }));

        // Now allow a late reconnect to succeed; registry already holds "ko-KR".
        connects.lock().unwrap().push_back(Ok(ConnectedSnapshot {
            initial_text: String::new(),
            launched_by_us: true,
        }));
        assert!(wait_for(Duration::from_secs(2), || {
            switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
        }));

        stop.stop();
        handle.join().unwrap();
    }

    #[test]
    fn lf_t4_retrying_same_locale_after_failed_or_needs_restart_succeeds() {
        // Case A: NeedsRestart -> retry same locale (KoKr) -> closes and succeeds -> Set(KoKr).
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(DynamicRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_writes: Mutex::new(VecDeque::new()),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            });
            let connects = Arc::new(Mutex::new(VecDeque::from([
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                }),
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
            ])));
            let close_results = Arc::new(Mutex::new(VecDeque::from([false, true])));
            let backend = DynamicLocaleBackend {
                connects,
                close_results,
                default_text: String::new(),
                connect_count: Arc::new(AtomicUsize::new(0)),
                trace,
                switch: Arc::clone(&switch),
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&switch))
                .with_registry(reg);
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || Box::new(source).run(Box::new(|_| {}), stop_clone));

            assert!(wait_for(Duration::from_secs(2), || {
                switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                switch.state()
                    == CaptionLocaleState::NeedsRestart {
                        to: CaptionLocale::KoKr,
                    }
            }));

            // Retry the exact same locale.
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
            }));
            stop.stop();
            handle.join().unwrap();
        }

        // Case B: Failed (write error) -> retry same locale (KoKr) -> succeeds -> Set(KoKr).
        {
            let trace = Arc::new(Mutex::new(Vec::<String>::new()));
            let switch = Arc::new(CaptionLocaleSwitch::new(CaptionLocaleState::Unknown));
            let reg = Arc::new(DynamicRegistry {
                current: Mutex::new(Some("en-US".to_string())),
                fail_writes: Mutex::new(VecDeque::from([true, false])),
                trace: Arc::clone(&trace),
                switch: Arc::clone(&switch),
            });
            let connects = Arc::new(Mutex::new(VecDeque::from([
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: true,
                }),
            ])));
            let connect_count = Arc::new(AtomicUsize::new(0));
            let backend = DynamicLocaleBackend {
                connects,
                close_results: Arc::new(Mutex::new(VecDeque::from([true, true]))),
                default_text: String::new(),
                connect_count: Arc::clone(&connect_count),
                trace,
                switch: Arc::clone(&switch),
            };
            let cfg = LiveCaptionsConfig {
                poll_interval_ms: 10,
                baseline_settle_timeout: Duration::ZERO,
                ..LiveCaptionsConfig::default()
            };
            let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
                .with_locale_switch(Arc::clone(&switch))
                .with_registry(reg);
            let stop = StopToken::new();
            let stop_clone = stop.clone();
            let handle = thread::spawn(move || Box::new(source).run(Box::new(|_| {}), stop_clone));

            assert!(wait_for(Duration::from_secs(2), || {
                switch.state() == CaptionLocaleState::Set(CaptionLocale::EnUs)
            }));
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                connect_count.load(Ordering::SeqCst) >= 2
                    && matches!(
                        switch.state(),
                        CaptionLocaleState::Failed {
                            to: CaptionLocale::KoKr,
                            ..
                        }
                    )
            }));

            // Retry the exact same locale after Failed.
            switch.request(CaptionLocale::KoKr);
            assert!(wait_for(Duration::from_secs(2), || {
                connect_count.load(Ordering::SeqCst) >= 3
                    && switch.state() == CaptionLocaleState::Set(CaptionLocale::KoKr)
            }));
            stop.stop();
            handle.join().unwrap();
        }
    }

    #[test]
    fn lf_t5_mic_option_sync_first_enable_uses_single_pass_and_records_original() {
        struct SinglePassMicBackend {
            prev_value: bool,
            read_calls: Arc<AtomicUsize>,
            set_calls: Arc<Mutex<Vec<bool>>>,
            single_pass_calls: Arc<Mutex<Vec<bool>>>,
        }

        impl CaptionBackend for SinglePassMicBackend {
            fn connect(
                &mut self,
                _timeout: Duration,
                _hide: bool,
                stop: &StopToken,
            ) -> Result<ConnectedSnapshot, ConnectError> {
                if stop.is_stopped() {
                    return Err(ConnectError::Stopped);
                }
                Ok(ConnectedSnapshot {
                    initial_text: String::new(),
                    launched_by_us: false,
                })
            }

            fn read_text(&mut self) -> Result<String, String> {
                Ok(String::new())
            }

            fn disconnect(&mut self) {}

            fn include_microphone(&self) -> Result<bool, String> {
                self.read_calls.fetch_add(1, Ordering::SeqCst);
                Ok(self.prev_value)
            }

            fn set_include_microphone(&mut self, on: bool) -> Result<(), String> {
                self.set_calls.lock().unwrap().push(on);
                self.prev_value = on;
                Ok(())
            }

            fn set_include_microphone_returning_prev(&mut self, on: bool) -> Result<bool, String> {
                self.single_pass_calls.lock().unwrap().push(on);
                let prev = self.prev_value;
                self.prev_value = on;
                Ok(prev)
            }
        }

        let read_calls = Arc::new(AtomicUsize::new(0));
        let set_calls = Arc::new(Mutex::new(Vec::new()));
        let single_pass_calls = Arc::new(Mutex::new(Vec::new()));
        let switch = Arc::new(MicCaptionsSwitch::new());
        switch.set_desired(true);

        let backend = SinglePassMicBackend {
            prev_value: false,
            read_calls: Arc::clone(&read_calls),
            set_calls: Arc::clone(&set_calls),
            single_pass_calls: Arc::clone(&single_pass_calls),
        };
        let cfg = LiveCaptionsConfig {
            poll_interval_ms: 10,
            baseline_settle_timeout: Duration::ZERO,
            ..LiveCaptionsConfig::default()
        };
        let source = LiveCaptionsSource::with_backend(cfg, Arc::new(SystemClock), backend)
            .with_mic_switch(Arc::clone(&switch));
        let stop = StopToken::new();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || Box::new(source).run(Box::new(|_| {}), stop_clone));

        assert!(wait_for(Duration::from_secs(2), || {
            switch.state() == MicCaptionsState::On
        }));
        assert_eq!(read_calls.load(Ordering::SeqCst), 0);
        assert!(set_calls.lock().unwrap().is_empty());
        assert_eq!(*single_pass_calls.lock().unwrap(), vec![true]);

        // Turning off restores false because original value (false) was recorded in the single pass.
        switch.set_desired(false);
        assert!(wait_for(Duration::from_secs(2), || {
            switch.state() == MicCaptionsState::Off
        }));
        assert_eq!(*set_calls.lock().unwrap(), vec![false]);

        stop.stop();
        handle.join().unwrap();
    }
}

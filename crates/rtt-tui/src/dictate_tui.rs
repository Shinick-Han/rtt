//! Resident Control TUI of `rtt dictate` (`docs/dictate-control-tui-plan.md` v4, section 6).
//!
//! Waits for the PC hotkey and the phone at the same time and switches dictation settings with one
//! key, saving them to `dictate.json`.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Write};
use std::mem;
use std::num::NonZeroIsize;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use rtt_core::{Lang, StopToken};
use rtt_runtime::dictate::{
    current_local_date, load_dictate_prefs, save_dictate_prefs, DictateCostRecorder, DictatePrefs,
    PendingUtterance, TodayCost,
};
use rtt_runtime::remote::{RemoteBridge, RemoteEvent};
use rtt_uicommon::hotkey::{parse_hotkey, HoldEvent, HotkeyHandle};
use rtt_uicommon::inject::{foreground_top_hwnd, is_shutdown_requested, ConsoleCtrlGuard};

use crate::cli::{DictateCliArgs, DictateMode, DEFAULT_DICTATE_HOTKEY};
use crate::dictate::{
    finish_usage, inject_op, mode_label, preview_tail, render_qr, usage_warning, DeliveryWorker,
    DictateControl, DictateHost, DictateSessionInit, SonioxHost, WorkerUiEvent, REMOTE_WEB_URL,
    USAGE_SAVE_BUDGET,
};
use crate::key_config::korean_jamo_for_ascii_letter;
use crate::terminal::LiveTerminal;
use crate::wrap::{display_width, wrap_text};

const EVENT_POLL: Duration = Duration::from_millis(20);
const HEALTH_POLL: Duration = Duration::from_millis(50);
const MAX_LOG_LINES: usize = 200;

const HELP: &str = "m:Mode  h:Hold/Toggle  r:Remote  p:QR  t:Translate  s:Auto-Enter  q/^C:Quit";
const HELP_NARROW: &str = "m:Mode h:Hold r:Rem p:QR t:Lang s:Enter q:Quit";
const PICKER_HELP: &str = "Up/Down:Move  Enter:Select  Backspace/0:Off  Esc/t:Cancel";

/// Recognizes the Control TUI's own window, which must never be typed into.
///
/// It is locked once, after observations in two different event-loop ticks saw the same foreground
/// window. Until then the latest observed window is treated as the own one.
#[derive(Debug, Default)]
pub(crate) struct SelfWindowTracker {
    self_top_hwnd: Option<NonZeroIsize>,
    pending: Option<(NonZeroIsize, u64)>,
}

impl SelfWindowTracker {
    /// Records the foreground window at startup (tick 0) or while the Control TUI receives a key.
    pub(crate) fn observe(&mut self, foreground: Option<NonZeroIsize>, tick: u64) {
        if self.self_top_hwnd.is_some() {
            return;
        }
        match (foreground, self.pending) {
            (Some(fg), Some((seen, seen_tick))) if fg == seen && tick != seen_tick => {
                self.self_top_hwnd = Some(fg);
            }
            _ => self.pending = foreground.map(|fg| (fg, tick)),
        }
    }

    pub(crate) fn is_self_window(&self, top_hwnd: NonZeroIsize) -> bool {
        let pending = self.pending.map(|(hwnd, _)| hwnd);
        self.self_top_hwnd.or(pending) == Some(top_hwnd)
    }
}

struct ResolvedStartupPrefs {
    /// Settings of this run: the saved ones plus command-line overrides.
    active: DictatePrefs,
    /// What `dictate.json` holds.
    persisted: DictatePrefs,
    notice: Option<String>,
}

/// Held modifiers would turn text typed during a `Live` + `Hold` utterance into shortcuts.
fn has_modifiers(hotkey: &str) -> bool {
    parse_hotkey(hotkey).is_some_and(|chord| chord.chord_modifiers() != 0)
}

/// Applies command-line flags to the saved settings for this run only.
fn resolve_startup_prefs(loaded: &DictatePrefs, args: &DictateCliArgs) -> ResolvedStartupPrefs {
    let mut active = DictatePrefs {
        live: loaded.live || args.mode == DictateMode::Live,
        hold: loaded.hold || args.hold,
        remote: loaded.remote || args.remote,
        to: args.to.or(loaded.to),
        submit: loaded.submit || args.submit,
    };
    let mut notice = None;
    if active.live && active.hold && has_modifiers(&args.hotkey) {
        let used = if args.hold {
            active.live = false;
            "Batch"
        } else {
            active.hold = false;
            "Toggle"
        };
        notice = Some(format!(
            "[warn] Live + Hold does not work with {}; using {used} for this run",
            args.hotkey
        ));
    }
    ResolvedStartupPrefs {
        active,
        persisted: loaded.clone(),
        notice,
    }
}

/// Whether dictation may go on with only the phone when the hotkey cannot be registered.
fn allows_remote_only(active: &DictatePrefs, args: &DictateCliArgs) -> bool {
    active.remote && !args.hold && args.hotkey == DEFAULT_DICTATE_HOTKEY
}

/// Connection to the phone; tests supply a fake.
trait RemoteLink: Send + 'static {
    fn pairing_url(&self) -> String;
    fn try_event(&self) -> Option<RemoteEvent>;
    fn stop_active_connection(&self);
}

impl RemoteLink for RemoteBridge {
    fn pairing_url(&self) -> String {
        self.pairing_url(REMOTE_WEB_URL)
    }

    fn try_event(&self) -> Option<RemoteEvent> {
        self.events_rx().try_recv().ok()
    }

    fn stop_active_connection(&self) {
        self.stop_active_connection();
    }
}

/// Result of one start request, shared only with the thread that serves it.
enum StartSlot<B> {
    Pending,
    Cancelled,
    Ready(Result<B, String>),
}

fn lock_slot<B>(slot: &Mutex<StartSlot<B>>) -> MutexGuard<'_, StartSlot<B>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

enum RemoteState<B> {
    Off,
    Starting {
        stop: StopToken,
        save_on_ready: bool,
        slot: Arc<Mutex<StartSlot<B>>>,
        thread: JoinHandle<()>,
    },
    Active {
        bridge: B,
        /// Secret: only ever drawn on the interactive screen.
        pairing_url: String,
        /// QR code for an area of the given columns and rows, or `None` if it does not fit.
        cached_qr: Option<(u16, u16, Option<String>)>,
        connected: bool,
    },
}

type StartLinkFn<B> = dyn Fn(&str, &StopToken) -> Result<B, String> + Send + Sync;

/// Starts and stops the phone connection without ever blocking the TUI thread: starting it waits
/// for the network, and dropping it waits for its threads.
struct RemoteManager<B> {
    start_link: Arc<StartLinkFn<B>>,
    state: RemoteState<B>,
    draining_threads: Vec<JoinHandle<()>>,
}

impl<B: RemoteLink> RemoteManager<B> {
    fn new(
        start_link: impl Fn(&str, &StopToken) -> Result<B, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            start_link: Arc::new(start_link),
            state: RemoteState::Off,
            draining_threads: Vec::new(),
        }
    }

    fn start(&mut self, mode_label: String, save_on_ready: bool) -> Result<(), String> {
        let stop = StopToken::new();
        let slot = Arc::new(Mutex::new(StartSlot::Pending));
        let start_link = Arc::clone(&self.start_link);
        let (start_stop, start_slot) = (stop.clone(), Arc::clone(&slot));
        let thread = thread::Builder::new()
            .name("rtt-remote-start".to_string())
            .spawn(move || {
                let started = start_link(&mode_label, &start_stop);
                let mut slot = lock_slot(&start_slot);
                if matches!(*slot, StartSlot::Pending) {
                    *slot = StartSlot::Ready(started);
                } else {
                    // Cancelled: a bridge that started anyway shuts down here, outside the lock.
                    drop(slot);
                    drop(started);
                }
            })
            .map_err(|err| format!("Could not start the remote: {err}"))?;
        self.state = RemoteState::Starting {
            stop,
            save_on_ready,
            slot,
            thread,
        };
        Ok(())
    }

    /// Takes the result of a finished start; `Ok` holds its `save_on_ready`.
    fn poll_start(&mut self) -> Option<Result<bool, String>> {
        let RemoteState::Starting {
            save_on_ready,
            slot,
            ..
        } = &self.state
        else {
            return None;
        };
        let save_on_ready = *save_on_ready;
        let ready = {
            let mut slot = lock_slot(slot);
            if matches!(*slot, StartSlot::Pending) {
                return None;
            }
            mem::replace(&mut *slot, StartSlot::Cancelled)
        };
        let StartSlot::Ready(started) = ready else {
            return None;
        };
        let (state, outcome) = match started {
            Ok(bridge) => {
                let active = RemoteState::Active {
                    pairing_url: bridge.pairing_url(),
                    bridge,
                    cached_qr: None,
                    connected: false,
                };
                (active, Ok(save_on_ready))
            }
            Err(err) => (RemoteState::Off, Err(err)),
        };
        if let RemoteState::Starting { thread, .. } = mem::replace(&mut self.state, state) {
            self.draining_threads.push(thread);
        }
        Some(outcome)
    }

    fn stop(&mut self) {
        match mem::replace(&mut self.state, RemoteState::Off) {
            RemoteState::Off => {}
            RemoteState::Starting {
                stop, slot, thread, ..
            } => {
                stop.stop();
                let abandoned = mem::replace(&mut *lock_slot(&slot), StartSlot::Cancelled);
                if let StartSlot::Ready(Ok(bridge)) = abandoned {
                    self.drain(bridge);
                }
                self.draining_threads.push(thread);
            }
            RemoteState::Active { bridge, .. } => {
                bridge.stop_active_connection();
                self.drain(bridge);
            }
        }
    }

    fn drain(&mut self, bridge: B) {
        self.draining_threads
            .push(thread::spawn(move || drop(bridge)));
    }

    fn try_event(&self) -> Option<RemoteEvent> {
        match &self.state {
            RemoteState::Active { bridge, .. } => bridge.try_event(),
            _ => None,
        }
    }

    fn set_connected(&mut self, now: bool) {
        if let RemoteState::Active { connected, .. } = &mut self.state {
            *connected = now;
        }
    }

    /// State names for the wide and the narrow header.
    fn labels(&self) -> (&'static str, &'static str) {
        match self.state {
            RemoteState::Off => ("off", "off"),
            RemoteState::Starting { .. } => ("starting...", "..."),
            RemoteState::Active {
                connected: false, ..
            } => ("ready", "on"),
            RemoteState::Active {
                connected: true, ..
            } => ("connected", "on"),
        }
    }

    /// Pairing URL and its QR code if it fits in `area`; `None` unless the remote is active.
    fn pairing(&mut self, area: Rect) -> Option<(&str, Option<&str>)> {
        let RemoteState::Active {
            pairing_url,
            cached_qr,
            ..
        } = &mut self.state
        else {
            return None;
        };
        let size = (area.width, area.height);
        let cached = cached_qr.as_ref().map(|(cols, rows, _)| (*cols, *rows));
        if cached != Some(size) {
            *cached_qr = Some((size.0, size.1, render_qr(pairing_url, size)));
        }
        let qr = cached_qr.as_ref().and_then(|(_, _, qr)| qr.as_deref());
        Some((pairing_url.as_str(), qr))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ControlKey {
    Mode,
    Hold,
    Remote,
    Qr,
    Translate,
    Submit,
    Quit,
}

impl ControlKey {
    const ALL: [(Self, char); 7] = [
        (Self::Mode, 'm'),
        (Self::Hold, 'h'),
        (Self::Remote, 'r'),
        (Self::Qr, 'p'),
        (Self::Translate, 't'),
        (Self::Submit, 's'),
        (Self::Quit, 'q'),
    ];

    fn from_code(code: KeyCode) -> Option<Self> {
        let KeyCode::Char(ch) = code else {
            return None;
        };
        let mut keys = Self::ALL.into_iter();
        keys.find(|(_, letter)| is_letter(ch, *letter))
            .map(|(key, _)| key)
    }
}

/// Matches `letter` in either case, or the Korean jamo typed by the same key.
fn is_letter(ch: char, letter: char) -> bool {
    ch.eq_ignore_ascii_case(&letter) || korean_jamo_for_ascii_letter(letter) == Some(ch)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Log,
    Qr,
    Picker,
}

/// Where settings are saved, and how the hotkey works in this run.
struct ControlConfig {
    data_dir: PathBuf,
    persisted: DictatePrefs,
    /// An unreadable `dictate.json` is never overwritten.
    corrupt: bool,
    hotkey: String,
    local_available: bool,
}

struct ControlApp<H: DictateHost, B> {
    control: DictateControl<H>,
    remote: RemoteManager<B>,
    ui_rx: mpsc::Receiver<WorkerUiEvent>,
    /// `None` leaves costs out of the screen.
    cost: Option<Arc<DictateCostRecorder>>,
    app_stop: StopToken,
    config: ControlConfig,
    /// Keys that are still down; Windows repeats their `Press`.
    held_keys: HashSet<ControlKey>,
    /// Selected row of the open language picker: 0 is off, then [`Lang::ALL`].
    picker: Option<usize>,
    show_qr: bool,
    preview: String,
    log: VecDeque<String>,
    /// Save warning that no drawn log has shown yet.
    pending_usage_warning: Option<String>,
    last_day: String,
    today_usd: Option<f64>,
}

impl<H: DictateHost, B: RemoteLink> ControlApp<H, B> {
    fn new(
        control: DictateControl<H>,
        remote: RemoteManager<B>,
        ui_rx: mpsc::Receiver<WorkerUiEvent>,
        cost: Option<Arc<DictateCostRecorder>>,
        app_stop: StopToken,
        config: ControlConfig,
    ) -> Self {
        Self {
            control,
            remote,
            ui_rx,
            cost,
            app_stop,
            config,
            held_keys: HashSet::new(),
            picker: None,
            show_qr: false,
            preview: String::new(),
            log: VecDeque::new(),
            pending_usage_warning: None,
            last_day: current_local_date(),
            today_usd: None,
        }
    }

    fn active(&self) -> DictatePrefs {
        self.control.starter.active.borrow().clone()
    }

    fn set_active(&self, change: impl FnOnce(&mut DictatePrefs)) {
        change(&mut self.control.starter.active.borrow_mut());
    }

    fn push_log(&mut self, line: impl Into<String>) {
        if self.log.len() == MAX_LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line.into());
    }

    /// Saves one changed setting, leaving command-line overrides of the others out of the file.
    fn save(&mut self, change: impl FnOnce(&mut DictatePrefs)) {
        if self.config.corrupt {
            return;
        }
        let mut next = self.config.persisted.clone();
        change(&mut next);
        match save_dictate_prefs(&self.config.data_dir, &next) {
            Ok(()) => self.config.persisted = next,
            Err(err) => self.push_log(format!("[warn] Could not save dictate.json: {err}")),
        }
    }

    /// Takes in everything that happened since the last tick.
    fn tick(&mut self) {
        self.remote
            .draining_threads
            .retain(|thread| !thread.is_finished());
        self.poll_remote_start();
        while let Some(event) = self.remote.try_event() {
            self.on_remote_event(event);
        }
        while let Ok(event) = self.ui_rx.try_recv() {
            match event {
                WorkerUiEvent::Preview(text) => self.preview = text,
                WorkerUiEvent::Sent(line) | WorkerUiEvent::Notice(line) => self.push_log(line),
                WorkerUiEvent::UsageWarn(line) => self.on_usage_warning(line),
            }
        }
        self.sync_cost();
    }

    fn sync_cost(&mut self) {
        let Some(cost) = self.cost.clone() else {
            return;
        };
        let shown_day = self.last_day.clone();
        cost.check_day_rollover(&mut self.last_day);
        if self.last_day != shown_day {
            self.today_usd = None;
        }
        match cost.today_cost(&self.last_day) {
            TodayCost::Amount(usd) => self.today_usd = Some(usd),
            TodayCost::Failed => self.today_usd = None,
            TodayCost::Unchanged => {}
        }
        if let Some(err) = cost.take_unreported_error() {
            self.on_usage_warning(usage_warning(&err));
        }
    }

    fn on_usage_warning(&mut self, line: String) {
        self.push_log(line.clone());
        self.pending_usage_warning = Some(line);
    }

    // Remote

    fn start_remote(&mut self, save_on_ready: bool) {
        let label = mode_label(self.active().to);
        match self.remote.start(label, save_on_ready) {
            Ok(()) => self.push_log("[remote] Starting..."),
            Err(err) => self.on_remote_failed(&err),
        }
    }

    fn on_remote_failed(&mut self, err: &str) {
        self.set_active(|active| active.remote = false);
        self.push_log(format!("[error] {err}"));
    }

    fn poll_remote_start(&mut self) {
        match self.remote.poll_start() {
            None => {}
            Some(Ok(save_on_ready)) => {
                self.show_qr = true;
                self.push_log("[remote] Ready \u{2014} scan QR (press p to hide)");
                if save_on_ready {
                    self.save(|prefs| prefs.remote = true);
                }
            }
            Some(Err(err)) => self.on_remote_failed(&err),
        }
    }

    fn stop_remote(&mut self, persist_off: bool) {
        self.control.disconnect_remote();
        self.remote.stop();
        self.show_qr = false;
        if persist_off {
            self.set_active(|active| active.remote = false);
            self.push_log("[remote] Off");
            self.save(|prefs| prefs.remote = false);
        }
    }

    fn on_remote_event(&mut self, event: RemoteEvent) {
        let connected = matches!(event, RemoteEvent::Connected { .. });
        // Handling the event forgets the connection, so compare its number first.
        let disconnected = match &event {
            RemoteEvent::Disconnected { conn_gen } => {
                self.control.remote_conn_gen() == Some(*conn_gen)
            }
            _ => false,
        };
        self.control.on_remote_event(event);
        if connected {
            self.remote.set_connected(true);
            self.show_qr = false;
            self.push_log("[remote] Phone connected");
        } else if disconnected {
            self.remote.set_connected(false);
            self.push_log("[remote] Phone disconnected");
        }
    }

    // Keys

    /// Handles a key while `foreground` has the focus. `Break` quits.
    fn on_key(
        &mut self,
        key: KeyEvent,
        foreground: Option<NonZeroIsize>,
        tick: u64,
    ) -> ControlFlow<()> {
        let control_key = ControlKey::from_code(key.code);
        if key.kind == KeyEventKind::Release {
            if let Some(control_key) = control_key {
                self.held_keys.remove(&control_key);
            }
            return ControlFlow::Continue(());
        }
        if key.kind == KeyEventKind::Press {
            let mut self_window = self.control.starter.self_window.borrow_mut();
            self_window.observe(foreground, tick);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if ctrl && !alt && matches!(key.code, KeyCode::Char(ch) if is_letter(ch, 'c')) {
            return ControlFlow::Break(());
        }
        if ctrl || alt {
            return ControlFlow::Continue(());
        }
        if let Some(control_key) = control_key {
            if key.kind != KeyEventKind::Press || !self.held_keys.insert(control_key) {
                return ControlFlow::Continue(());
            }
        }
        if let Some(selected) = self.picker {
            self.on_picker_key(key.code, control_key, selected);
            return ControlFlow::Continue(());
        }
        match control_key {
            Some(ControlKey::Quit) => return ControlFlow::Break(()),
            Some(control_key) => self.on_control_key(control_key),
            None => {}
        }
        ControlFlow::Continue(())
    }

    fn on_control_key(&mut self, key: ControlKey) {
        let active = self.active();
        let chord = has_modifiers(&self.config.hotkey);
        match key {
            ControlKey::Mode => {
                let live = !active.live;
                if live && active.hold && chord {
                    self.set_active(|active| active.hold = false);
                    self.push_log(format!(
                        "[info] Live + Hold does not work with {}; using Toggle",
                        self.config.hotkey
                    ));
                }
                self.set_active(|active| active.live = live);
                self.save(|prefs| prefs.live = live);
            }
            ControlKey::Hold => {
                let hold = !active.hold;
                if hold && active.live && chord {
                    self.push_log(format!(
                        "[info] Hold does not work with {} in Live; press m for Batch first",
                        self.config.hotkey
                    ));
                    return;
                }
                self.set_active(|active| active.hold = hold);
                self.save(|prefs| prefs.hold = hold);
            }
            ControlKey::Remote => {
                if matches!(self.remote.state, RemoteState::Off) {
                    self.set_active(|active| active.remote = true);
                    self.start_remote(true);
                } else {
                    self.stop_remote(true);
                }
            }
            ControlKey::Qr => {
                if matches!(self.remote.state, RemoteState::Active { .. }) {
                    self.show_qr = !self.show_qr;
                } else {
                    self.push_log("[info] The QR code appears once the remote is ready (r)");
                }
            }
            ControlKey::Translate => {
                let row = Lang::ALL
                    .iter()
                    .position(|lang| Some(*lang) == active.to)
                    .map_or(0, |index| index + 1);
                self.picker = Some(row);
            }
            ControlKey::Submit => {
                let submit = !active.submit;
                self.set_active(|active| active.submit = submit);
                self.save(|prefs| prefs.submit = submit);
            }
            // Handled by `on_key`.
            ControlKey::Quit => {}
        }
    }

    fn on_picker_key(&mut self, code: KeyCode, control_key: Option<ControlKey>, selected: usize) {
        match code {
            KeyCode::Up => self.picker = Some(selected.saturating_sub(1)),
            KeyCode::Down => self.picker = Some((selected + 1).min(Lang::ALL.len())),
            KeyCode::Enter => {
                let to = selected.checked_sub(1).map(|index| Lang::ALL[index]);
                self.choose_language(to);
            }
            KeyCode::Backspace | KeyCode::Char('0') => self.choose_language(None),
            KeyCode::Esc => self.picker = None,
            _ if control_key == Some(ControlKey::Translate) => self.picker = None,
            _ => {}
        }
    }

    fn choose_language(&mut self, to: Option<Lang>) {
        self.picker = None;
        self.set_active(|active| active.to = to);
        self.save(|prefs| prefs.to = to);
    }

    // Screen

    fn view(&self) -> View {
        if self.picker.is_some() {
            View::Picker
        } else if self.show_qr && matches!(self.remote.state, RemoteState::Active { .. }) {
            View::Qr
        } else {
            View::Log
        }
    }

    /// Call after a frame reached the screen.
    fn on_drawn(&mut self) {
        if self.view() == View::Log {
            self.pending_usage_warning = None;
        }
    }

    fn header_text(&self, width: u16) -> String {
        let active = self.active();
        let hotkey = &self.config.hotkey;
        let mode = if active.live { "Live" } else { "Batch" };
        let to = active.to.map_or("Off", Lang::code);
        let (remote, remote_narrow) = self.remote.labels();
        let (hold, hold_narrow) = if active.hold {
            ("Hold", "Hold")
        } else {
            ("Toggle", "Tgl")
        };
        let (enter, enter_narrow) = if active.submit {
            ("auto", "auto")
        } else {
            ("manual", "man")
        };
        let cost = |label: &str| {
            let usd = self.today_usd;
            usd.map_or_else(String::new, |usd| format!(" | {label}${usd:.4}"))
        };
        let wide = format!(
            "rtt dictate | {mode} | {hold} ({hotkey}) | Remote: {remote} | To: {to} | Enter: {enter}{}",
            cost("Today ")
        );
        if display_width(&wide) <= usize::from(width) {
            return wide;
        }
        format!(
            "dictate | {mode} | {hold_narrow}({hotkey}) | Rem:{remote_narrow} | To:{to} | Ent:{enter_narrow}{}",
            cost("")
        )
    }

    fn footer_text(&self, width: u16) -> &'static str {
        if self.picker.is_some() {
            PICKER_HELP
        } else if HELP.len() <= usize::from(width) {
            HELP
        } else {
            HELP_NARROW
        }
    }

    fn status_text(&self, width: u16) -> String {
        if !self.preview.is_empty() {
            // Leave room for "> ".
            let tail = preview_tail(&self.preview, usize::from(width).saturating_sub(2));
            return format!("> {tail}");
        }
        if let Some(source) = self.control.recording_source() {
            return format!("Listening ({source})...");
        }
        if !self.config.local_available {
            return "Local: unavailable | Speak from the phone".to_string();
        }
        let press = if self.active().hold { "hold" } else { "press" };
        let hotkey = &self.config.hotkey;
        format!("Ready: focus another window and {press} {hotkey} to speak")
    }

    fn render(&mut self, frame: &mut Frame<'_>) {
        let dim = Style::default().fg(Color::DarkGray);
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let header_line = Paragraph::new(self.header_text(header.width)).style(dim);
        frame.render_widget(header_line, header);
        match self.view() {
            View::Log => self.render_log(frame, body),
            View::Qr => self.render_pairing(frame, body),
            View::Picker => self.render_picker(frame, body),
        }
        let footer_line = Paragraph::new(self.footer_text(footer.width)).style(dim);
        frame.render_widget(footer_line, footer);
    }

    /// Draws the status line and as many of the newest log lines as fit.
    fn render_log(&self, frame: &mut Frame<'_>, area: Rect) {
        let [status, log] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        frame.render_widget(Paragraph::new(self.status_text(status.width)), status);

        let height = usize::from(log.height);
        let mut rows = VecDeque::new();
        for line in self.log.iter().rev() {
            if rows.len() >= height {
                break;
            }
            for row in wrap_text(line, usize::from(log.width)).into_iter().rev() {
                rows.push_front(Line::raw(row));
            }
        }
        let hidden = rows.len().saturating_sub(height);
        let lines: Vec<Line<'_>> = rows.into_iter().skip(hidden).collect();
        frame.render_widget(Paragraph::new(lines), log);
    }

    fn render_pairing(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some((url, qr)) = self.remote.pairing(area) else {
            return;
        };
        let width = usize::from(area.width);
        let Some(qr) = qr else {
            let mut rows =
                vec!["Enlarge terminal to show QR, or open URL on your phone:".to_string()];
            rows.extend(wrap_text(url, width));
            rows.push("Do not share or screenshot this QR/URL.".to_string());
            let lines: Vec<Line<'_>> = rows.into_iter().map(Line::raw).collect();
            frame.render_widget(Paragraph::new(lines), area);
            return;
        };

        let lines: Vec<Line<'_>> = qr.lines().map(Line::raw).collect();
        // `render_qr` returned a code that fits in `area`.
        let qr_area = Rect {
            width: lines.first().map_or(0, Line::width) as u16,
            height: lines.len() as u16,
            ..area
        }
        .intersection(area);
        // Black on white whatever the terminal theme: some cameras reject inverted codes.
        let black_on_white = Style::default()
            .fg(Color::Rgb(0, 0, 0))
            .bg(Color::Rgb(255, 255, 255));
        frame.render_widget(Paragraph::new(lines).style(black_on_white), qr_area);

        let rest = Rect {
            y: area.y + qr_area.height,
            height: area.height - qr_area.height,
            ..area
        };
        let rows = wrap_text(&format!("Pairing URL (do not share): {url}"), width);
        // Part of a URL would only mislead.
        if rows.len() <= usize::from(rest.height) {
            let lines: Vec<Line<'_>> = rows.into_iter().map(Line::raw).collect();
            frame.render_widget(Paragraph::new(lines), rest);
        }
    }

    fn render_picker(&self, frame: &mut Frame<'_>, area: Rect) {
        let selected = self.picker.unwrap_or(0);
        let languages = Lang::ALL.iter();
        let languages = languages.map(|lang| format!("{} ({})", lang.label(), lang.code()));
        let height = usize::from(area.height);
        let lines: Vec<Line<'_>> = std::iter::once("Off (ko+en)".to_string())
            .chain(languages)
            .enumerate()
            .map(|(row, label)| {
                if row == selected {
                    let highlight = Style::default().add_modifier(Modifier::REVERSED);
                    Line::styled(format!("> {label}"), highlight)
                } else {
                    Line::raw(format!("  {label}"))
                }
            })
            .skip((selected + 1).saturating_sub(height))
            .take(height)
            .collect();
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// Stops recording, typing and the phone connection, and waits for their threads. Returns a
    /// save warning that was never drawn, to print once the terminal is restored.
    fn shutdown(
        mut self,
        delivery_thread: JoinHandle<()>,
        hotkey_handle: Option<HotkeyHandle>,
    ) -> Option<String> {
        self.app_stop.stop();
        self.control.cancel_local();
        self.stop_remote(false);
        let Self {
            control,
            remote,
            ui_rx,
            mut pending_usage_warning,
            ..
        } = self;
        // Closes the delivery queue, so utterances that were not typed yet are discarded.
        drop(control);
        let _ = delivery_thread.join();
        for event in ui_rx.try_iter() {
            if let WorkerUiEvent::UsageWarn(line) = event {
                pending_usage_warning = Some(line);
            }
        }
        if let Some(handle) = hotkey_handle {
            handle.stop_and_join();
        }
        for thread in remote.draining_threads {
            let _ = thread.join();
        }
        pending_usage_warning
    }
}

/// Runs the Control TUI until `q` or `Ctrl+C`.
pub(crate) fn run_control_tui(
    data_dir: &Path,
    args: &DictateCliArgs,
    session: DictateSessionInit,
) -> Result<(), String> {
    let DictateSessionInit {
        _instance_guard,
        api_key,
        stt_options,
        cost_recorder,
    } = session;
    let _ctrl_guard = ConsoleCtrlGuard::install()?;
    let app_stop = StopToken::new();

    let loaded = load_dictate_prefs(data_dir);
    let ResolvedStartupPrefs {
        active,
        persisted,
        notice,
    } = resolve_startup_prefs(&loaded.prefs, args);
    let mut notices = loaded.notices;
    notices.extend(notice);

    let (hold_tx, hold_rx) = mpsc::channel::<HoldEvent>();
    let on_event = move |event| {
        let _ = hold_tx.send(event);
    };
    let hotkey = args.hotkey.clone();
    let started =
        HotkeyHandle::start_hold_checked(hotkey.clone(), app_stop.clone(), Box::new(on_event));
    let hotkey_handle = match started {
        Ok(handle) => Some(handle),
        Err(err) if allows_remote_only(&active, args) => {
            notices.push(format!("[warn] Local: unavailable: {err}"));
            None
        }
        Err(err) => return Err(err),
    };
    // Shared by every `Enter`, so one for the phone never lands while the PC hotkey is held.
    let trigger_held = hotkey_handle
        .as_ref()
        .map(HotkeyHandle::trigger_held)
        .unwrap_or_default();

    let mut terminal =
        LiveTerminal::enter().map_err(|err| format!("Could not open the dictate screen: {err}"))?;
    let startup_foreground = foreground_top_hwnd();

    let cost = Some(Arc::clone(&cost_recorder));
    let host = SonioxHost {
        api_key,
        cost_recorder: Arc::clone(&cost_recorder),
        app_stop: app_stop.clone(),
    };
    let remote_at_startup = active.remote;
    let (control, worker) = DictateControl::spawn(
        host,
        stt_options,
        active,
        &app_stop,
        cost.clone(),
        PendingUtterance::wait,
        move |op, target, primary_stop, secondary_stop| {
            inject_op(op, target, primary_stop, secondary_stop, &trigger_held)
        },
    )?;
    let DeliveryWorker { thread, ui_rx } = worker;
    (control.starter.self_window.borrow_mut()).observe(startup_foreground, 0);

    let link_stop = app_stop.clone();
    let remote = RemoteManager::new(move |mode_label: &str, stop: &StopToken| {
        let stop = stop.clone();
        RemoteBridge::start(mode_label, link_stop.clone(), move || stop.is_stopped())
    });
    let config = ControlConfig {
        data_dir: data_dir.to_path_buf(),
        persisted,
        corrupt: loaded.corrupt,
        hotkey,
        local_available: hotkey_handle.is_some(),
    };
    let mut app = ControlApp::new(control, remote, ui_rx, cost, app_stop, config);
    for notice in notices {
        app.push_log(notice);
    }
    if remote_at_startup {
        app.start_remote(false);
    }

    let result = run_loop(&mut terminal, &mut app, &hold_rx);
    let shutdown_deadline = Instant::now() + USAGE_SAVE_BUDGET;
    let undrawn_warning = app.shutdown(thread, hotkey_handle);
    let restored = terminal.restore();
    // Anything printed before the restore would vanish with the alternate screen.
    if let Some(warning) = undrawn_warning {
        eprintln!("{warning}");
    }
    finish_usage(&cost_recorder, shutdown_deadline);
    let _ = writeln!(io::stderr(), "rtt dictate stopped.");
    result
        .and(restored)
        .map_err(|err| format!("Dictate screen terminal error: {err}"))
}

fn run_loop<H: DictateHost, B: RemoteLink>(
    terminal: &mut LiveTerminal,
    app: &mut ControlApp<H, B>,
    hold_rx: &mpsc::Receiver<HoldEvent>,
) -> io::Result<()> {
    let mut last_health_check = Instant::now();
    let mut tick = 0;
    while !is_shutdown_requested(&app.app_stop) {
        tick += 1;
        if last_health_check.elapsed() >= HEALTH_POLL {
            last_health_check = Instant::now();
            app.control.check_early_failure();
        }
        for event in hold_rx.try_iter() {
            app.control.on_hold_event(event);
        }
        app.tick();
        terminal.terminal_mut().draw(|frame| app.render(frame))?;
        app.on_drawn();

        let mut wait = EVENT_POLL;
        while event::poll(wait)? {
            if let Event::Key(key) = event::read()? {
                if app.on_key(key, foreground_top_hwnd(), tick).is_break() {
                    return Ok(());
                }
            }
            wait = Duration::ZERO;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::Terminal;
    use rtt_runtime::remote::RemoteClientMsg;

    use crate::dictate::tests::{
        failed_recorder, fake_phone, seeded_recorder, spawn_control, World,
    };

    const NONE: KeyModifiers = KeyModifiers::NONE;
    /// The Control TUI's own window; the fake world starts with window 1 focused.
    const OWN: isize = 9;

    fn hwnd(id: isize) -> NonZeroIsize {
        NonZeroIsize::new(id).unwrap()
    }

    /// As long as a real one, whose QR code takes 57 x 29 cells.
    fn pairing_url() -> String {
        let (addr, token) = ("a".repeat(80), "b".repeat(22));
        format!("{REMOTE_WEB_URL}#c=tc{addr}&t={token}")
    }

    /// Scripted tunnel startup. Counts the links it started and those that shut down.
    #[derive(Clone, Default)]
    struct Network {
        online: Arc<AtomicBool>,
        fails: Arc<AtomicBool>,
        /// Starts even if it was cancelled meanwhile.
        ignores_stop: Arc<AtomicBool>,
        drop_delay: Duration,
        started: Arc<AtomicUsize>,
        dropped: Arc<AtomicUsize>,
        conn_stop: StopToken,
    }

    impl Network {
        fn start(&self, stop: &StopToken) -> Result<FakeLink, String> {
            while !self.online.load(Ordering::Acquire) {
                if stop.is_stopped() && !self.ignores_stop.load(Ordering::Acquire) {
                    return Err("Cancelled while starting tailcat".to_string());
                }
                thread::sleep(Duration::from_millis(1));
            }
            if self.fails.load(Ordering::Acquire) {
                return Err("Install tailcat".to_string());
            }
            self.started.fetch_add(1, Ordering::AcqRel);
            Ok(FakeLink(self.clone()))
        }
    }

    struct FakeLink(Network);

    impl RemoteLink for FakeLink {
        fn pairing_url(&self) -> String {
            pairing_url()
        }

        fn try_event(&self) -> Option<RemoteEvent> {
            None
        }

        fn stop_active_connection(&self) {
            self.0.conn_stop.stop();
        }
    }

    impl Drop for FakeLink {
        fn drop(&mut self) {
            thread::sleep(self.0.drop_delay);
            self.0.dropped.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    struct Rig {
        app: ControlApp<Rc<World>, FakeLink>,
        delivery_thread: JoinHandle<()>,
        world: Rc<World>,
        net: Network,
        dir: PathBuf,
        tick: u64,
    }

    /// A Control TUI over `dictate.json` holding `saved`, or over no file if it is empty.
    fn rig(tag: &str, saved: &str, hotkey: &str) -> Rig {
        rig_on(tag, saved, hotkey, Network::default())
    }

    fn rig_on(tag: &str, saved: &str, hotkey: &str, net: Network) -> Rig {
        let name = format!("rtt_tui_dictate_control_{tag}_{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        if !saved.is_empty() {
            fs::write(dir.join("dictate.json"), saved).unwrap();
        }
        let args = DictateCliArgs {
            hotkey: hotkey.to_string(),
            ..DictateCliArgs::default()
        };
        let loaded = load_dictate_prefs(&dir);
        let startup = resolve_startup_prefs(&loaded.prefs, &args);
        let app_stop = StopToken::new();
        let (world, control, worker) = spawn_control(startup.active, &app_stop, None);
        let link_net = net.clone();
        let remote = RemoteManager::new(move |_: &str, stop: &StopToken| link_net.start(stop));
        let config = ControlConfig {
            data_dir: dir.clone(),
            persisted: startup.persisted,
            corrupt: loaded.corrupt,
            hotkey: args.hotkey,
            local_available: true,
        };
        Rig {
            app: ControlApp::new(control, remote, worker.ui_rx, None, app_stop, config),
            delivery_thread: worker.thread,
            world,
            net,
            dir,
            tick: 0,
        }
    }

    impl Rig {
        /// Sends one key event in its own tick. Returns whether it quits.
        fn key(&mut self, code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> bool {
            self.tick += 1;
            let key = KeyEvent::new_with_kind(code, modifiers, kind);
            self.app.on_key(key, Some(hwnd(OWN)), self.tick).is_break()
        }

        fn press(&mut self, code: KeyCode) -> bool {
            self.key(code, NONE, KeyEventKind::Press)
        }

        fn release(&mut self, code: KeyCode) {
            self.key(code, NONE, KeyEventKind::Release);
        }

        fn tap(&mut self, ch: char) -> bool {
            let quits = self.press(KeyCode::Char(ch));
            self.release(KeyCode::Char(ch));
            quits
        }

        fn saved(&self) -> DictatePrefs {
            load_dictate_prefs(&self.dir).prefs
        }

        fn logged(&self, text: &str) -> usize {
            let lines = self.app.log.iter();
            lines.filter(|line| line.contains(text)).count()
        }

        fn remote_label(&self) -> &'static str {
            self.app.remote.labels().0
        }

        fn wait_for_remote(&mut self, label: &str) {
            wait_until(label, || {
                self.app.tick();
                self.remote_label() == label
            });
        }

        /// Turns the remote on and waits until it is ready.
        fn remote_on(&mut self) {
            self.net.online.store(true, Ordering::Release);
            self.tap('r');
            self.wait_for_remote("ready");
        }

        fn draw(&mut self, width: u16, height: u16) -> Buffer {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| self.app.render(frame)).unwrap();
            self.app.on_drawn();
            terminal.backend().buffer().clone()
        }

        /// Screen rows without trailing spaces.
        fn screen(&mut self, width: u16, height: u16) -> Vec<String> {
            let buffer = self.draw(width, height);
            (0..height)
                .map(|y| {
                    let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
                    row.trim_end().to_string()
                })
                .collect()
        }

        /// Quits like `run_control_tui` and returns the warning left for the restored terminal.
        fn close(self) -> Option<String> {
            let warning = self.app.shutdown(self.delivery_thread, None);
            let _ = fs::remove_dir_all(&self.dir);
            warning
        }
    }

    // Own window

    #[test]
    fn own_window_is_blocked_before_any_key_and_other_windows_are_not() {
        let mut tracker = SelfWindowTracker::default();
        assert!(!tracker.is_self_window(hwnd(OWN)));
        tracker.observe(None, 0);
        assert!(!tracker.is_self_window(hwnd(OWN)));
        tracker.observe(Some(hwnd(OWN)), 0);
        assert!(tracker.is_self_window(hwnd(OWN)));
        assert!(!tracker.is_self_window(hwnd(1)));
        // Keys of one tick may all be delayed, so they count once.
        tracker.observe(Some(hwnd(OWN)), 0);
        assert_eq!(tracker.self_top_hwnd, None);
    }

    #[test]
    fn own_window_locks_with_the_first_key_and_delayed_keys_never_replace_it() {
        let mut tracker = SelfWindowTracker::default();
        tracker.observe(Some(hwnd(OWN)), 0);
        tracker.observe(Some(hwnd(OWN)), 1);
        assert_eq!(tracker.self_top_hwnd, Some(hwnd(OWN)));
        for tick in 2..5 {
            tracker.observe(Some(hwnd(1)), tick);
        }
        tracker.observe(None, 5);
        assert!(tracker.is_self_window(hwnd(OWN)));
        assert!(!tracker.is_self_window(hwnd(1)));
    }

    #[test]
    fn focus_switch_at_startup_is_corrected_by_keys_in_the_control_tui() {
        let mut tracker = SelfWindowTracker::default();
        tracker.observe(Some(hwnd(1)), 0);
        assert!(tracker.is_self_window(hwnd(1)));
        tracker.observe(Some(hwnd(OWN)), 1);
        assert!(tracker.is_self_window(hwnd(OWN)));
        assert!(!tracker.is_self_window(hwnd(1)));
        assert_eq!(tracker.self_top_hwnd, None);
        tracker.observe(Some(hwnd(OWN)), 2);
        assert_eq!(tracker.self_top_hwnd, Some(hwnd(OWN)));

        let mut unknown = SelfWindowTracker::default();
        unknown.observe(Some(hwnd(1)), 0);
        unknown.observe(None, 1);
        assert!(!unknown.is_self_window(hwnd(1)));
    }

    #[test]
    fn a_key_press_locks_the_own_window_against_dictation() {
        let mut r = rig("own_window", "", "rctrl");
        r.tap('m');
        r.tap('m');
        r.tap('m');
        assert!(r.app.active().live);
        r.world.foreground.set(OWN);
        r.app.control.on_hold_event(HoldEvent::Press);
        r.app.tick();
        assert_eq!(r.logged("cannot type into the rtt dictate window"), 1);
        r.world.foreground.set(1);
        r.app.control.on_hold_event(HoldEvent::Press);
        assert_eq!(*r.world.started.borrow(), ["pc live=true to=off"]);
        r.close();
    }

    // Startup settings

    #[test]
    fn command_line_flags_override_saved_settings_for_one_run() {
        let saved = DictatePrefs {
            hold: true,
            to: Some(Lang::Ja),
            ..DictatePrefs::default()
        };
        let args = DictateCliArgs {
            mode: DictateMode::Live,
            to: Some(Lang::En),
            submit: true,
            remote: true,
            ..DictateCliArgs::default()
        };
        let startup = resolve_startup_prefs(&saved, &args);
        let active = DictatePrefs {
            live: true,
            hold: true,
            remote: true,
            to: Some(Lang::En),
            submit: true,
        };
        assert_eq!(startup.active, active);
        assert_eq!(startup.persisted, saved);
        assert_eq!(startup.notice, None);
        let unchanged = resolve_startup_prefs(&saved, &DictateCliArgs::default());
        assert_eq!(unchanged.active, saved);
    }

    #[test]
    fn a_chord_hotkey_drops_the_saved_half_of_live_hold_for_this_run() {
        let saved = DictatePrefs {
            live: true,
            hold: true,
            ..DictatePrefs::default()
        };
        // `--hold` on the command line wins over the saved Live; otherwise Live is kept.
        for (hold, live_after, hold_after) in [(false, true, false), (true, false, true)] {
            let args = DictateCliArgs {
                hotkey: "ctrl+shift+f9".to_string(),
                hold,
                ..DictateCliArgs::default()
            };
            let startup = resolve_startup_prefs(&saved, &args);
            let active = (startup.active.live, startup.active.hold);
            assert_eq!(active, (live_after, hold_after));
            assert_eq!(startup.persisted, saved);
            assert!(startup.notice.is_some());
        }
    }

    #[test]
    fn only_a_default_hotkey_may_fail_while_the_remote_is_on() {
        let remote = DictatePrefs {
            remote: true,
            ..DictatePrefs::default()
        };
        let default_args = DictateCliArgs::default();
        assert!(allows_remote_only(&remote, &default_args));
        assert!(!allows_remote_only(&DictatePrefs::default(), &default_args));
        let hold = DictateCliArgs {
            hold: true,
            ..DictateCliArgs::default()
        };
        let pause = DictateCliArgs {
            hotkey: "pause".to_string(),
            ..DictateCliArgs::default()
        };
        assert!(!allows_remote_only(&remote, &hold));
        assert!(!allows_remote_only(&remote, &pause));
    }

    // Keys

    #[test]
    fn letters_and_korean_jamo_switch_the_same_settings_and_save_them() {
        for [mode, hold, remote, qr, translate, submit, quit] in [
            ['m', 'h', 'r', 'p', 't', 's', 'q'],
            ['M', 'H', 'R', 'P', 'T', 'S', 'Q'],
            ['ㅡ', 'ㅗ', 'ㄱ', 'ㅔ', 'ㅅ', 'ㄴ', 'ㅂ'],
        ] {
            let mut r = rig("letters", "", "rctrl");
            r.net.online.store(true, Ordering::Release);
            assert!(!r.tap(mode));
            assert!(!r.tap(hold));
            assert!(!r.tap(submit));
            assert!(!r.tap(remote));
            r.wait_for_remote("ready");
            let all_on = DictatePrefs {
                live: true,
                hold: true,
                remote: true,
                to: None,
                submit: true,
            };
            assert_eq!(r.app.active(), all_on);
            assert_eq!(r.saved(), all_on);
            assert_eq!(r.app.view(), View::Qr);
            r.tap(qr);
            assert_eq!(r.app.view(), View::Log);
            r.tap(translate);
            assert_eq!(r.app.view(), View::Picker);
            r.tap(translate);
            r.tap(mode);
            r.tap(remote);
            assert!(!r.saved().live);
            assert!(!r.saved().remote);
            assert!(r.tap(quit));
            r.close();
        }
    }

    #[test]
    fn ctrl_and_alt_combinations_are_ignored_except_ctrl_c() {
        let mut r = rig("modifiers", "", "rctrl");
        let ctrl = KeyModifiers::CONTROL;
        for modifiers in [ctrl, KeyModifiers::ALT, ctrl | KeyModifiers::ALT] {
            for ch in ['m', 'h', 'r', 'p', 't', 's', 'q', 'ㅡ', 'ㅂ'] {
                assert!(!r.key(KeyCode::Char(ch), modifiers, KeyEventKind::Press));
            }
        }
        assert_eq!(r.app.active(), DictatePrefs::default());
        assert_eq!(r.app.view(), View::Log);
        assert!(!r.dir.join("dictate.json").exists());
        assert!(!r.tap('c'));
        assert!(!r.key(
            KeyCode::Char('c'),
            ctrl | KeyModifiers::ALT,
            KeyEventKind::Press
        ));
        for in_picker in [false, true] {
            if in_picker {
                r.tap('t');
            }
            for ch in ['c', 'C', 'ㅊ'] {
                assert!(r.key(KeyCode::Char(ch), ctrl, KeyEventKind::Press));
            }
        }
        r.close();
    }

    #[test]
    fn a_held_key_acts_once_until_released_even_across_the_picker() {
        let mut r = rig("latch", "", "rctrl");
        for _ in 0..4 {
            r.press(KeyCode::Char('h'));
        }
        assert!(r.app.active().hold);
        for _ in 0..4 {
            r.press(KeyCode::Char('t'));
        }
        assert_eq!(r.app.view(), View::Picker);
        // Released while the picker is open, in either input language.
        r.release(KeyCode::Char('t'));
        r.release(KeyCode::Char('ㅗ'));
        r.press(KeyCode::Char('t'));
        assert_eq!(r.app.view(), View::Log);
        r.press(KeyCode::Char('h'));
        assert!(!r.app.active().hold);
        // The key that closed the picker is still down.
        r.press(KeyCode::Char('t'));
        assert_eq!(r.app.view(), View::Log);
        r.release(KeyCode::Char('t'));
        r.press(KeyCode::Char('t'));
        assert_eq!(r.app.view(), View::Picker);
        r.close();
    }

    #[test]
    fn picker_moves_with_repeats_and_confirms_or_cancels() {
        let mut r = rig("picker", r#"{"to":"ko"}"#, "rctrl");
        r.tap('t');
        assert_eq!(r.app.picker, Some(2));
        r.press(KeyCode::Down);
        r.key(KeyCode::Down, NONE, KeyEventKind::Repeat);
        r.press(KeyCode::Up);
        // Other shortcuts do nothing here.
        assert!(!r.tap('q'));
        r.tap('m');
        r.press(KeyCode::Enter);
        assert_eq!(r.app.view(), View::Log);
        assert_eq!(r.app.active().to, Some(Lang::Ja));
        assert_eq!(r.saved().to, Some(Lang::Ja));
        assert!(!r.app.active().live);

        r.tap('t');
        for _ in 0..30 {
            r.press(KeyCode::Down);
        }
        assert_eq!(r.app.picker, Some(Lang::ALL.len()));
        r.press(KeyCode::Esc);
        r.tap('t');
        for _ in 0..30 {
            r.press(KeyCode::Up);
        }
        assert_eq!(r.app.picker, Some(0));
        r.tap('t');
        assert_eq!(r.app.view(), View::Log);
        assert_eq!(r.app.active().to, Some(Lang::Ja));

        for off in [KeyCode::Backspace, KeyCode::Char('0')] {
            r.app.choose_language(Some(Lang::En));
            r.tap('t');
            r.press(off);
            assert_eq!(r.app.view(), View::Log);
            assert_eq!(r.app.active().to, None);
            assert_eq!(r.saved().to, None);
        }
        r.close();
    }

    // Saving

    #[test]
    fn a_corrupt_file_is_never_overwritten() {
        let mut r = rig("corrupt", "{broken", "rctrl");
        r.remote_on();
        for ch in ['m', 'h', 's', 'r'] {
            r.tap(ch);
        }
        r.app.choose_language(Some(Lang::En));
        assert!(r.app.active().live);
        assert_eq!(r.app.active().to, Some(Lang::En));
        let raw = fs::read_to_string(r.dir.join("dictate.json")).unwrap();
        assert_eq!(raw, "{broken");
        r.close();
    }

    #[test]
    fn a_failed_save_keeps_the_setting_for_this_run_only() {
        let mut r = rig("save_failure", "", "rctrl");
        // A file where the data folder should be makes every save fail.
        let blocked = r.dir.join("blocked");
        fs::write(&blocked, "").unwrap();
        r.app.config.data_dir = blocked;
        r.tap('m');
        assert!(r.app.active().live);
        assert_eq!(r.app.config.persisted, DictatePrefs::default());
        assert_eq!(r.logged("[warn] Could not save dictate.json: "), 1);
        // The next save that works does not carry the failed one along.
        r.app.config.data_dir = r.dir.clone();
        r.tap('s');
        assert!(r.saved().submit);
        assert!(!r.saved().live);
        r.close();
    }

    #[test]
    fn command_line_overrides_are_not_saved_with_another_setting() {
        let mut r = rig("override", "", "rctrl");
        r.app.set_active(|active| active.live = true);
        r.tap('s');
        assert!(r.app.active().live);
        let only_submit = DictatePrefs {
            submit: true,
            ..DictatePrefs::default()
        };
        assert_eq!(r.saved(), only_submit);
        r.close();
    }

    #[test]
    fn a_chord_hotkey_never_combines_live_and_hold() {
        let mut r = rig("chord", r#"{"hold":true}"#, "ctrl+shift+f9");
        r.tap('m');
        let active = r.app.active();
        assert!(active.live && !active.hold);
        // The saved Hold stays for a hotkey that allows it.
        let saved = r.saved();
        assert!(saved.live && saved.hold);
        assert_eq!(r.logged("using Toggle"), 1);
        r.tap('h');
        assert!(!r.app.active().hold);
        assert_eq!(r.logged("press m for Batch first"), 1);
        r.close();
    }

    // Screen

    #[test]
    fn header_and_footer_fit_80_columns_and_expand_when_there_is_room() {
        let saved = r#"{"live":true,"hold":true,"to":"zh-Hans","submit":true}"#;
        let mut r = rig("header", saved, "rctrl");
        r.app.today_usd = Some(0.0142);
        let narrow = r.screen(80, 24);
        assert_eq!(
            narrow[0],
            "dictate | Live | Hold(rctrl) | Rem:off | To:zh-Hans | Ent:auto | $0.0142"
        );
        assert_eq!(narrow[23], HELP);
        assert_eq!(r.screen(70, 24)[23], HELP_NARROW);
        assert_eq!(
            r.screen(120, 24)[0],
            "rtt dictate | Live | Hold (rctrl) | Remote: off | To: zh-Hans | Enter: auto | Today $0.0142"
        );
        for (width, text) in [(80, HELP), (80, PICKER_HELP), (60, HELP_NARROW)] {
            assert!(display_width(text) <= width, "{text}");
        }
        for mode in ['m', 'h'] {
            r.tap(mode);
            assert!(display_width(&r.app.header_text(80)) <= 80);
        }
        r.close();
    }

    #[test]
    fn log_view_shows_the_status_and_follows_the_newest_lines() {
        let mut r = rig("log", "", "rctrl");
        for n in 0..300 {
            r.app.push_log(format!("line {n}"));
        }
        r.app.push_log("word ".repeat(30));
        assert_eq!(r.app.log.len(), MAX_LOG_LINES);
        let rows = r.screen(80, 24);
        assert!(rows[1].starts_with("Ready: focus another window and press rctrl"));
        assert_eq!(rows[20], "line 299");
        assert!(rows[21].starts_with("word ") && rows[22].starts_with("word "));

        r.app.preview = format!("{} end", "x".repeat(100));
        let rows = r.screen(80, 24);
        assert!(rows[1].starts_with("> x") && rows[1].ends_with(" end"));
        assert!(display_width(&rows[1]) <= 80);
        r.app.preview.clear();
        r.app.control.on_hold_event(HoldEvent::Press);
        assert_eq!(r.screen(80, 24)[1], "Listening (PC microphone)...");
        r.close();
    }

    #[test]
    fn a_small_terminal_shows_the_pairing_url_instead_of_a_clipped_qr() {
        let mut r = rig("qr_small", "", "rctrl");
        r.remote_on();
        r.app.preview = "speech".to_string();
        let rows = r.screen(80, 24);
        assert_eq!(
            rows[1],
            "Enlarge terminal to show QR, or open URL on your phone:"
        );
        assert_eq!(rows[2..4].concat(), pairing_url());
        assert_eq!(rows[4], "Do not share or screenshot this QR/URL.");
        assert_eq!(rows[23], HELP);
        assert!(!rows.iter().any(|row| row.contains("speech")));
        r.tap('p');
        assert_eq!(r.screen(80, 24)[1], "> speech");
        // The secret stays on the QR view.
        assert_eq!(r.logged("#c="), 0);
        r.close();
    }

    #[test]
    fn an_80x34_terminal_shows_the_whole_qr_in_black_on_white() {
        let mut r = rig("qr_full", "", "rctrl");
        r.remote_on();
        let qr = render_qr(&pairing_url(), (80, 32)).expect("QR fits");
        let qr_rows: Vec<&str> = qr.lines().collect();
        assert_eq!((qr_rows[0].chars().count(), qr_rows.len()), (57, 29));

        let buffer = r.draw(80, 34);
        let (black, white) = (Color::Rgb(0, 0, 0), Color::Rgb(255, 255, 255));
        for (y, expected) in (1u16..).zip(&qr_rows) {
            let row: String = (0..57u16).map(|x| buffer[(x, y)].symbol()).collect();
            assert_eq!(row, *expected);
            assert!((0..57u16).all(|x| buffer[(x, y)].fg == black && buffer[(x, y)].bg == white));
            assert_ne!(buffer[(57, y)].bg, white);
        }
        let rows = r.screen(80, 34);
        assert_eq!(rows[30], "Pairing URL (do not share):");
        assert_eq!(rows[31..33].concat(), pairing_url());
        assert_eq!(rows[33], HELP);

        // A new size is laid out again.
        assert!(r.screen(80, 24)[1].starts_with("Enlarge terminal"));
        r.close();
    }

    #[test]
    fn picker_screen_highlights_the_selection_and_scrolls_to_it() {
        let mut r = rig("picker_screen", "", "rctrl");
        r.tap('t');
        let rows = r.screen(80, 24);
        assert_eq!(rows[1], "> Off (ko+en)");
        assert_eq!(rows[2], "  English (en)");
        assert_eq!(rows[15], "  Russian (ru)");
        assert_eq!(rows[23], PICKER_HELP);
        let buffer = r.draw(80, 24);
        assert!(buffer[(0, 1)].modifier.contains(Modifier::REVERSED));
        assert!(!buffer[(0, 2)].modifier.contains(Modifier::REVERSED));

        for _ in 0..Lang::ALL.len() {
            r.press(KeyCode::Down);
        }
        let rows = r.screen(80, 7);
        assert_eq!(rows[5], "> Russian (ru)");
        r.close();
    }

    // Usage cost

    #[test]
    fn a_save_warning_hidden_by_the_qr_or_picker_is_left_for_the_terminal() {
        for hidden_by in ["qr", "picker", "nothing"] {
            let mut r = rig("hidden_warning", "", "rctrl");
            match hidden_by {
                "qr" => r.remote_on(),
                "picker" => {
                    r.tap('t');
                }
                _ => {}
            }
            let (usage_dir, recorder) = failed_recorder("control_hidden_warning");
            r.app.cost = Some(recorder);
            r.app.tick();
            assert_eq!(r.logged("[warn] Could not save usage.json: "), 1);
            r.draw(80, 34);
            let warning = r.close();
            if hidden_by == "nothing" {
                assert_eq!(warning, None);
            } else {
                let warning = warning.expect(hidden_by);
                assert!(warning.starts_with("[warn] Could not save usage.json: "));
            }
            let _ = fs::remove_dir_all(&usage_dir);
        }
    }

    #[test]
    fn a_save_warning_is_not_repeated_once_the_log_was_drawn() {
        let mut r = rig("drawn_warning", "", "rctrl");
        r.tap('t');
        r.app.on_usage_warning("[warn] save failed".to_string());
        r.draw(80, 24);
        r.press(KeyCode::Esc);
        assert!(r.app.pending_usage_warning.is_some());
        let rows = r.screen(80, 24);
        assert_eq!(rows[2], "[warn] save failed");
        assert_eq!(r.close(), None);
    }

    #[test]
    fn a_save_warning_that_arrives_during_shutdown_is_kept() {
        let mut r = rig("late_warning", "", "rctrl");
        r.draw(80, 24);
        let (ui_tx, ui_rx) = mpsc::channel();
        for event in [
            WorkerUiEvent::UsageWarn("[warn] late".to_string()),
            WorkerUiEvent::Notice("[cancelled]".to_string()),
        ] {
            ui_tx.send(event).unwrap();
        }
        r.app.ui_rx = ui_rx;
        assert_eq!(r.close().as_deref(), Some("[warn] late"));
    }

    #[test]
    fn todays_cost_starts_over_at_midnight() {
        let mut r = rig("midnight", "", "rctrl");
        let (usage_dir, recorder) = seeded_recorder("control_midnight");
        r.app.cost = Some(recorder);
        r.app.last_day = "2000-01-01".to_string();
        r.app.today_usd = Some(9.0);
        r.app.tick();
        assert_eq!(r.app.last_day, current_local_date());
        assert_eq!(r.app.today_usd, Some(0.0142));
        r.close();
        let _ = fs::remove_dir_all(&usage_dir);
    }

    // Remote

    #[test]
    fn cancelling_a_start_returns_at_once_and_saves_only_off() {
        // Even a tunnel that comes up after the cancel is shut down in the background.
        for ignores_stop in [false, true] {
            let mut r = rig("cancel_start", "", "rctrl");
            r.net.ignores_stop.store(ignores_stop, Ordering::Release);
            r.tap('r');
            assert_eq!(r.remote_label(), "starting...");
            r.tap('p');
            assert_eq!(r.app.view(), View::Log);
            assert!(!r.dir.join("dictate.json").exists());
            let started = Instant::now();
            r.tap('r');
            assert!(started.elapsed() < Duration::from_millis(500));
            assert_eq!(r.remote_label(), "off");
            assert!(!r.app.active().remote && !r.saved().remote);
            if ignores_stop {
                r.net.online.store(true, Ordering::Release);
            }
            wait_until("start thread ends", || {
                r.app.tick();
                r.app.remote.draining_threads.is_empty()
            });
            let expected = usize::from(ignores_stop);
            assert_eq!(r.net.started.load(Ordering::Acquire), expected);
            assert_eq!(r.net.dropped.load(Ordering::Acquire), expected);
            assert_eq!(r.remote_label(), "off");
            r.close();
        }
    }

    #[test]
    fn turning_off_a_started_remote_never_waits_for_its_shutdown() {
        // Off right after the tunnel is up but before the screen noticed, or once it is shown.
        for shown in [false, true] {
            let net = Network {
                drop_delay: Duration::from_secs(1),
                ..Network::default()
            };
            let mut r = rig_on("cancel_ready", "", "rctrl", net);
            r.net.online.store(true, Ordering::Release);
            r.tap('r');
            if shown {
                r.wait_for_remote("ready");
                assert!(r.saved().remote);
            } else {
                let RemoteState::Starting { thread, .. } = &r.app.remote.state else {
                    panic!("remote is starting");
                };
                wait_until("tunnel is up", || thread.is_finished());
            }
            let started = Instant::now();
            r.tap('r');
            assert!(started.elapsed() < Duration::from_millis(500));
            assert_eq!(r.remote_label(), "off");
            assert_eq!(r.app.view(), View::Log);
            assert!(!r.saved().remote);
            let net = r.net.clone();
            assert_eq!(net.dropped.load(Ordering::Acquire), 0);
            // Quitting waits for the tunnel, so no process is left behind.
            r.close();
            assert_eq!(net.dropped.load(Ordering::Acquire), 1);
        }
    }

    #[test]
    fn on_off_on_keeps_only_the_last_start() {
        let mut r = rig("on_off_on", "", "rctrl");
        r.net.ignores_stop.store(true, Ordering::Release);
        r.tap('r');
        r.tap('r');
        r.tap('r');
        assert_eq!(r.remote_label(), "starting...");
        r.net.online.store(true, Ordering::Release);
        r.wait_for_remote("ready");
        wait_until("the first tunnel is gone", || {
            r.net.dropped.load(Ordering::Acquire) == 1
        });
        r.app.tick();
        assert_eq!(r.remote_label(), "ready");
        assert_eq!(r.logged("[remote] Ready"), 1);
        assert!(r.app.active().remote && r.saved().remote);
        let net = r.net.clone();
        r.close();
        assert_eq!(net.started.load(Ordering::Acquire), 2);
        assert_eq!(net.dropped.load(Ordering::Acquire), 2);
    }

    #[test]
    fn a_failed_start_turns_the_remote_off_without_touching_the_file() {
        for saved in ["", r#"{"remote":true}"#] {
            let mut r = rig("start_fails", saved, "rctrl");
            r.net.online.store(true, Ordering::Release);
            r.net.fails.store(true, Ordering::Release);
            if saved.is_empty() {
                r.tap('r');
            } else {
                r.app.start_remote(false);
            }
            r.wait_for_remote("off");
            assert!(!r.app.active().remote);
            assert_eq!(r.logged("[error] Install tailcat"), 1);
            let raw = fs::read_to_string(r.dir.join("dictate.json")).unwrap_or_default();
            assert_eq!(raw, saved);
            r.close();
        }
    }

    #[test]
    fn a_remote_started_by_a_flag_is_not_saved() {
        let mut r = rig("one_shot", "", "rctrl");
        r.net.online.store(true, Ordering::Release);
        r.app.start_remote(false);
        r.wait_for_remote("ready");
        assert!(!r.dir.join("dictate.json").exists());
        r.close();
    }

    #[test]
    fn a_replaced_phones_disconnect_is_ignored() {
        let mut r = rig("stale_disconnect", "", "rctrl");
        r.remote_on();
        let phone = fake_phone(2, StopToken::new(), &Arc::default());
        r.app.control.connect_phone(phone);
        r.app.remote.set_connected(true);
        r.app
            .on_remote_event(RemoteEvent::Disconnected { conn_gen: 1 });
        assert_eq!(r.remote_label(), "connected");
        assert_eq!(r.app.control.remote_conn_gen(), Some(2));
        r.app
            .on_remote_event(RemoteEvent::Disconnected { conn_gen: 2 });
        assert_eq!(r.remote_label(), "ready");
        assert_eq!(r.app.control.remote_conn_gen(), None);
        assert_eq!(r.logged("[remote] Phone disconnected"), 1);
        r.close();
    }

    #[test]
    fn quitting_takes_less_than_500ms_whatever_is_running() {
        for remote_active in [false, true] {
            let mut r = rig("shutdown", r#"{"live":true}"#, "rctrl");
            if remote_active {
                r.remote_on();
                let phone = fake_phone(1, r.net.conn_stop.clone(), &Arc::default());
                r.app.control.connect_phone(phone);
                // A phone utterance that never gets its final result.
                for msg in [
                    RemoteClientMsg::Start { uid: 1 },
                    RemoteClientMsg::Stop { uid: 1 },
                ] {
                    let event = RemoteEvent::Message { conn_gen: 1, msg };
                    r.app.on_remote_event(event);
                }
            } else {
                r.tap('r');
            }
            r.app.control.on_hold_event(HoldEvent::Press);
            assert_eq!(
                r.app.control.recording_source(),
                Some("PC microphone"),
                "{remote_active}"
            );
            thread::sleep(Duration::from_millis(50));
            let net = r.net.clone();
            let saved = r.saved();
            let dir = r.dir.clone();
            let started = Instant::now();
            // Quitting is not the same as turning the remote off.
            r.app.shutdown(r.delivery_thread, None);
            assert!(started.elapsed() < Duration::from_millis(500));
            assert_eq!(load_dictate_prefs(&dir).prefs, saved);
            assert_eq!(
                net.dropped.load(Ordering::Acquire),
                net.started.load(Ordering::Acquire)
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

//! Windows global hotkey listener running on a dedicated Win32 message thread (T3.6).
//!
//! Supports both standard `RegisterHotKey` chords and standalone physical Right Ctrl (`rctrl`)
//! tracked via `WH_KEYBOARD_LL` (`docs/rctrl-ptt-plan.md` v3, Path 1).

use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rtt_core::StopToken;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
    LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP,
    WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

const HOTKEY_ID: i32 = 1;
const HOLD_POLL_INTERVAL: Duration = Duration::from_millis(20);
const RCTRL_SCAN_CODE: u32 = 0x1D;
const WM_APP_HOOK_EVENT: u32 = WM_APP + 1;
const HOOK_EVENT_DOWN: usize = 1;
const HOOK_EVENT_UP: usize = 2;
const DESKTOP_WATCH_MS: u32 = 200;

/// Parsed Windows global hotkey chord (`RegisterHotKey` modifiers and virtual-key code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    /// Win32 modifier mask (`MOD_CONTROL`, `MOD_ALT`, `MOD_SHIFT`, `MOD_WIN`, `MOD_NOREPEAT`).
    pub modifiers: u32,
    /// Win32 virtual-key code (`VK_*` or ASCII `'A'..='Z'` / `'0'..='9'`).
    pub vk: u32,
}

impl ParsedHotkey {
    /// Returns the modifier bitmask with `MOD_NOREPEAT` stripped for chord conflict comparison.
    #[must_use]
    pub const fn chord_modifiers(self) -> u32 {
        self.modifiers & !MOD_NOREPEAT.0
    }

    /// Returns `true` if this chord is bare `Enter` with no modifiers.
    #[must_use]
    pub const fn is_bare_enter(self) -> bool {
        self.chord_modifiers() == 0 && self.vk == 0x0D
    }

    /// Returns `true` if this chord is `Ctrl+C`.
    #[must_use]
    pub const fn is_ctrl_c(self) -> bool {
        self.chord_modifiers() == MOD_CONTROL.0 && self.vk == (b'C' as u32)
    }
}

fn set_vk(slot: &mut Option<u32>, code: u32) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(code);
    Some(())
}

/// Parses a chord string such as `"ctrl+alt+r"` or `"ctrl+shift+f9"` into Win32 hotkey fields.
///
/// Returns `None` if the chord has no valid trigger key or contains an unknown token.
#[must_use]
pub fn parse_hotkey(spec: &str) -> Option<ParsedHotkey> {
    let mut mods = MOD_NOREPEAT.0;
    let mut vk: Option<u32> = None;

    for raw_part in spec.split('+') {
        let part = raw_part.trim().to_ascii_lowercase();
        if part.is_empty() {
            continue;
        }
        match part.as_str() {
            "alt" => mods |= MOD_ALT.0,
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" | "super" | "meta" => mods |= MOD_WIN.0,
            "space" => set_vk(&mut vk, 0x20)?,
            "enter" | "return" => set_vk(&mut vk, 0x0D)?,
            "tab" => set_vk(&mut vk, 0x09)?,
            "esc" | "escape" => set_vk(&mut vk, 0x1B)?,
            "pause" => set_vk(&mut vk, 0x13)?,
            "insert" | "ins" => set_vk(&mut vk, 0x2D)?,
            token if token.len() == 1 => {
                let ch = token.as_bytes()[0];
                if ch.is_ascii_alphanumeric() {
                    set_vk(&mut vk, u32::from(ch.to_ascii_uppercase()))?;
                } else {
                    return None;
                }
            }
            token if token.starts_with('f') && token.len() >= 2 => {
                let num: u32 = token[1..].parse().ok()?;
                if (1..=24).contains(&num) {
                    set_vk(&mut vk, 0x70 + num - 1)?;
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }

    Some(ParsedHotkey {
        modifiers: mods,
        vk: vk?,
    })
}

/// Global dictation hotkey trigger: either a standard `RegisterHotKey` chord or standalone
/// physical Right Ctrl (`rctrl`) tracked via `WH_KEYBOARD_LL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyTrigger {
    /// Standard Win32 `RegisterHotKey` chord.
    Chord(ParsedHotkey),
    /// Standalone physical Right Ctrl (`scanCode == 0x1D` with `LLKHF_EXTENDED`).
    RightCtrl,
}

/// Push-to-talk (hold) event emitted by [`HotkeyHandle::start_hold_checked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEvent {
    /// Trigger key pressed; start capturing audio.
    Press,
    /// Trigger key released cleanly; finalize and deliver utterance.
    Release,
    /// Input tracking was interrupted (e.g. UAC / lock desktop); cancel without delivering.
    Cancel,
}

/// Parses a dictation hotkey string: standalone `"rctrl"` or any valid [`parse_hotkey`] chord.
#[must_use]
pub fn parse_hotkey_trigger(spec: &str) -> Option<HotkeyTrigger> {
    if spec.trim().eq_ignore_ascii_case("rctrl") {
        return Some(HotkeyTrigger::RightCtrl);
    }
    parse_hotkey(spec).map(HotkeyTrigger::Chord)
}

/// Handle owning the dedicated global hotkey thread.
///
/// Stopping posts `WM_QUIT` to the thread's Win32 message queue so it exits well within 500ms.
pub struct HotkeyHandle {
    thread_id: Option<u32>,
    stop: StopToken,
    trigger_held: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

enum HotkeyAction {
    Trigger(Box<dyn Fn() + Send + 'static>),
    Hold(Box<dyn Fn(HoldEvent) + Send + 'static>),
}

/// Matches physical Right Ctrl (`scanCode == 0x1D` + `LLKHF_EXTENDED`), excluding injected input.
fn is_rctrl_hook_event(scan_code: u32, flags: u32) -> bool {
    (flags & LLKHF_INJECTED.0) == 0
        && scan_code == RCTRL_SCAN_CODE
        && (flags & LLKHF_EXTENDED.0) != 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookDecision {
    Pass,
    Swallow,
    Post(u32, usize),
}

struct LlHookState {
    thread_id: u32,
    pressed: bool,
    trigger_held: Arc<AtomicBool>,
}

impl LlHookState {
    fn on_key_message(&mut self, msg: u32, scan_code: u32, flags: u32) -> HookDecision {
        if !is_rctrl_hook_event(scan_code, flags) {
            return HookDecision::Pass;
        }
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN if !self.pressed => {
                self.set_pressed(true);
                HookDecision::Post(self.thread_id, HOOK_EVENT_DOWN)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => HookDecision::Swallow,
            WM_KEYUP | WM_SYSKEYUP if self.pressed => {
                self.set_pressed(false);
                HookDecision::Post(self.thread_id, HOOK_EVENT_UP)
            }
            // Never swallow orphan Up events so pre-existing Ctrl state releases cleanly.
            _ => HookDecision::Pass,
        }
    }

    fn set_pressed(&mut self, pressed: bool) {
        self.pressed = pressed;
        self.trigger_held.store(pressed, Ordering::Release);
    }
}

thread_local! {
    static LL_HOOK_STATE: RefCell<Option<LlHookState>> = const { RefCell::new(None) };
}

fn with_ll_state<R>(f: impl FnOnce(&mut LlHookState) -> R) -> Option<R> {
    LL_HOOK_STATE
        .try_with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
        .ok()
        .flatten()
}

unsafe extern "system" fn ll_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code != HC_ACTION as i32 {
        // SAFETY: Win32 requires forwarding non-HC_ACTION events without dereferencing `l_param`.
        return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
    }
    // SAFETY: For `WH_KEYBOARD_LL` + `HC_ACTION`, `l_param` points to a valid `KBDLLHOOKSTRUCT`.
    let kb = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
    let decision = with_ll_state(|s| s.on_key_message(w_param.0 as u32, kb.scanCode, kb.flags.0))
        .unwrap_or(HookDecision::Pass);

    let pass = match decision {
        HookDecision::Pass => true,
        HookDecision::Swallow => false,
        HookDecision::Post(tid, ev) => {
            // SAFETY: `tid` is this thread's Win32 message queue created prior to hook install.
            let ok = unsafe { PostThreadMessageW(tid, WM_APP_HOOK_EVENT, WPARAM(ev), LPARAM(0)) }
                .is_ok();
            if !ok && ev == HOOK_EVENT_DOWN {
                let _ = with_ll_state(|s| s.set_pressed(false));
                true
            } else {
                // On failed Up post, TLS `pressed` is already false; WM_TIMER recovers Release.
                false
            }
        }
    };
    if pass {
        // SAFETY: Forwards unswallowed or rolled-back events along the low-level hook chain.
        unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
    } else {
        LRESULT(1)
    }
}

fn is_input_desktop_accessible() -> bool {
    // SAFETY: `OpenInputDesktop` handle is closed immediately on `Ok`.
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) } {
        Ok(hdesk) => {
            // SAFETY: `hdesk` was returned by `OpenInputDesktop` above.
            let _ = unsafe { CloseDesktop(hdesk) };
            true
        }
        Err(_) => false,
    }
}

trait LlLoopOps {
    fn start_timer(&mut self) -> Option<NonZeroUsize>;
    fn kill_timer(&mut self, id: NonZeroUsize);
    fn clear_trigger_held(&mut self);
    fn reset_tls(&mut self);
    fn emit(&mut self, ev: HoldEvent);
}

#[derive(Default)]
struct LlLoopState {
    down_active: bool,
    active_timer_id: Option<NonZeroUsize>,
}

impl LlLoopState {
    fn clear_timer(&mut self, ops: &mut impl LlLoopOps) {
        if let Some(id) = self.active_timer_id.take() {
            ops.kill_timer(id);
        }
    }

    fn on_down(&mut self, stopped: bool, ops: &mut impl LlLoopOps) {
        if self.down_active {
            self.on_up(stopped, ops);
        }
        if stopped {
            return;
        }
        if let Some(id) = ops.start_timer() {
            self.down_active = true;
            self.active_timer_id = Some(id);
            ops.emit(HoldEvent::Press);
        } else {
            // B1: Never start an unmonitored capture if SetTimer fails (returns 0).
            ops.reset_tls();
            log::warn!("SetTimer failed for rctrl watch timer; ignoring key press");
        }
    }

    fn on_up(&mut self, stopped: bool, ops: &mut impl LlLoopOps) {
        self.clear_timer(ops);
        if std::mem::replace(&mut self.down_active, false) && !stopped {
            ops.emit(HoldEvent::Release);
        }
    }

    fn on_timer(
        &mut self,
        wparam: usize,
        stopped: bool,
        tls_pressed: bool,
        desktop_ok: bool,
        ops: &mut impl LlLoopOps,
    ) {
        if self.active_timer_id.map(NonZeroUsize::get) != Some(wparam) {
            return;
        }
        if !tls_pressed {
            self.on_up(stopped, ops);
        } else if !desktop_ok {
            // Cancel once, stop timer, and clear `trigger_held`, while intentionally keeping TLS
            // `pressed = true` until an observed physical `WM_KEYUP` clears it. This prevents any
            // slow or delayed OS repeat Down from re-triggering Hold or Toggle after recovery (B3).
            self.clear_timer(ops);
            if std::mem::replace(&mut self.down_active, false) {
                ops.clear_trigger_held();
                if !stopped {
                    ops.emit(HoldEvent::Cancel);
                }
            }
        }
    }
}

fn is_vk_down(vk: i32) -> bool {
    // SAFETY: `GetAsyncKeyState` is a stateless query of current physical key state.
    let state = unsafe { GetAsyncKeyState(vk) };
    (state as u16 & 0x8000) != 0
}

fn is_chord_held(parsed: ParsedHotkey) -> bool {
    if !is_vk_down(parsed.vk as i32) {
        return false;
    }
    if (parsed.modifiers & MOD_CONTROL.0) != 0 && !is_vk_down(i32::from(VK_CONTROL.0)) {
        return false;
    }
    if (parsed.modifiers & MOD_ALT.0) != 0 && !is_vk_down(i32::from(VK_MENU.0)) {
        return false;
    }
    if (parsed.modifiers & MOD_SHIFT.0) != 0 && !is_vk_down(i32::from(VK_SHIFT.0)) {
        return false;
    }
    if (parsed.modifiers & MOD_WIN.0) != 0
        && !is_vk_down(i32::from(VK_LWIN.0))
        && !is_vk_down(i32::from(VK_RWIN.0))
    {
        return false;
    }
    true
}

impl HotkeyHandle {
    fn unregistered(stop: StopToken) -> Self {
        Self {
            thread_id: None,
            stop,
            trigger_held: Arc::new(AtomicBool::new(false)),
            join: None,
        }
    }

    /// Spawns the global hotkey thread for `hotkey_spec`.
    ///
    /// Calls `on_trigger` whenever the hotkey fires (without stealing window focus) and
    /// `on_failed` once if the chord is invalid or `RegisterHotKey` fails.
    pub fn start(
        hotkey_spec: String,
        stop: StopToken,
        on_trigger: Box<dyn Fn() + Send + 'static>,
        on_failed: Box<dyn FnOnce() + Send + 'static>,
    ) -> Self {
        let Some(parsed) = parse_hotkey(&hotkey_spec) else {
            log::warn!("invalid hotkey specification: {hotkey_spec:?}");
            on_failed();
            return Self::unregistered(stop);
        };
        Self::spawn_hotkey_thread(stop.clone(), move |tid, ready_tx, stop, held| {
            run_chord_loop(
                hotkey_spec,
                parsed,
                tid,
                ready_tx,
                stop,
                HotkeyAction::Trigger(on_trigger),
                held,
                Some(on_failed),
            );
        })
        .unwrap_or_else(|_| Self::unregistered(stop))
    }

    /// Spawns the global hotkey thread for `hotkey_spec` (`rctrl` or a `RegisterHotKey` chord),
    /// returning an error if parsing or OS registration fails.
    pub fn start_checked(
        hotkey_spec: String,
        stop: StopToken,
        on_trigger: Box<dyn Fn() + Send + 'static>,
    ) -> Result<Self, String> {
        Self::start_checked_with_action(hotkey_spec, stop, HotkeyAction::Trigger(on_trigger))
    }

    /// Spawns the global hotkey thread in push-to-talk (hold) mode (`rctrl` or a `RegisterHotKey`
    /// chord), returning an error if parsing or OS registration fails.
    pub fn start_hold_checked(
        hotkey_spec: String,
        stop: StopToken,
        on_event: Box<dyn Fn(HoldEvent) + Send + 'static>,
    ) -> Result<Self, String> {
        Self::start_checked_with_action(hotkey_spec, stop, HotkeyAction::Hold(on_event))
    }

    fn start_checked_with_action(
        hotkey_spec: String,
        stop: StopToken,
        action: HotkeyAction,
    ) -> Result<Self, String> {
        match parse_hotkey_trigger(&hotkey_spec) {
            None => Err(format!("Invalid hotkey specification: {hotkey_spec:?}")),
            Some(HotkeyTrigger::Chord(parsed)) => {
                Self::spawn_hotkey_thread(stop, move |tid, ready_tx, stop, held| {
                    run_chord_loop(hotkey_spec, parsed, tid, ready_tx, stop, action, held, None);
                })
            }
            Some(HotkeyTrigger::RightCtrl) => {
                Self::spawn_hotkey_thread(stop, move |tid, ready_tx, stop, held| {
                    run_rctrl_hook_loop(tid, ready_tx, stop, action, held);
                })
            }
        }
    }

    fn spawn_hotkey_thread(
        stop: StopToken,
        run: impl FnOnce(u32, mpsc::SyncSender<Result<u32, String>>, StopToken, Arc<AtomicBool>)
            + Send
            + 'static,
    ) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let thread_stop = stop.clone();
        let trigger_held = Arc::new(AtomicBool::new(false));
        let worker_held = Arc::clone(&trigger_held);

        let join = thread::Builder::new()
            .name("rtt-hotkey".to_string())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: Forces creation of this thread's Win32 message queue before setup.
                let tid = unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                run(tid, ready_tx, thread_stop, worker_held);
            })
            .map_err(|err| format!("Could not spawn hotkey thread: {err}"))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id: Some(thread_id),
                stop,
                trigger_held,
                join: Some(join),
            }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err("Hotkey thread exited before reporting registration status.".to_string())
            }
        }
    }

    /// Returns `true` if the hotkey or keyboard hook was successfully registered on Windows.
    #[must_use]
    pub fn is_registered(&self) -> bool {
        self.thread_id.is_some()
    }

    /// Returns the shared flag indicating whether the push-to-talk trigger key (`rctrl` or a
    /// held `RegisterHotKey` chord/bare key) is currently held down, used by text injection to
    /// preserve consecutive-PTT waiting.
    #[must_use]
    pub fn trigger_held(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.trigger_held)
    }

    #[cfg(test)]
    fn thread_id(&self) -> Option<u32> {
        self.thread_id
    }

    /// Signals the hotkey thread to quit and waits for it to finish.
    pub fn stop_and_join(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        self.stop.stop();
        self.trigger_held.store(false, Ordering::Release);
        if let Some(tid) = self.thread_id.take() {
            // SAFETY: `tid` is the Win32 thread ID whose message queue was created prior to
            // publishing; posting `WM_QUIT` wakes `GetMessageW` immediately.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

fn run_chord_hold_cycle(
    thread_stop: &StopToken,
    trigger_held: &AtomicBool,
    poll: Duration,
    mut is_held: impl FnMut() -> bool,
    on_event: &dyn Fn(HoldEvent),
) {
    trigger_held.store(true, Ordering::Release);
    on_event(HoldEvent::Press);
    while !thread_stop.is_stopped() && is_held() {
        if !poll.is_zero() {
            thread::sleep(poll);
        }
    }
    trigger_held.store(false, Ordering::Release);
    if !thread_stop.is_stopped() {
        on_event(HoldEvent::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_chord_loop(
    hotkey_spec: String,
    parsed: ParsedHotkey,
    thread_id: u32,
    ready_tx: mpsc::SyncSender<Result<u32, String>>,
    thread_stop: StopToken,
    action: HotkeyAction,
    trigger_held: Arc<AtomicBool>,
    on_failed: Option<Box<dyn FnOnce() + Send + 'static>>,
) {
    // SAFETY: Registers a thread-owned hotkey (`HWND::default()`) with validated modifiers/VK.
    if let Err(err) = unsafe {
        RegisterHotKey(
            Some(HWND::default()),
            HOTKEY_ID,
            HOT_KEY_MODIFIERS(parsed.modifiers),
            parsed.vk,
        )
    } {
        log::warn!("RegisterHotKey failed for {hotkey_spec:?}: {err}");
        let _ = ready_tx.send(Err(format!(
            "Could not register global hotkey {hotkey_spec:?} (another app may own it; try --hotkey)."
        )));
        if let Some(cb) = on_failed {
            cb();
        }
        return;
    }

    let _ = ready_tx.send(Ok(thread_id));
    let mut msg = MSG::default();
    while !thread_stop.is_stopped() {
        // SAFETY: Blocks on this thread's own message queue; `WM_QUIT` returns 0.
        if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
            break;
        }
        if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
            match &action {
                HotkeyAction::Trigger(on_trigger) => on_trigger(),
                HotkeyAction::Hold(on_event) => run_chord_hold_cycle(
                    &thread_stop,
                    &trigger_held,
                    HOLD_POLL_INTERVAL,
                    || is_chord_held(parsed),
                    on_event.as_ref(),
                ),
            }
        }
    }
    trigger_held.store(false, Ordering::Release);

    // SAFETY: Unregisters the thread-owned hotkey ID registered above.
    unsafe {
        let _ = UnregisterHotKey(Some(HWND::default()), HOTKEY_ID);
    }
}

struct Win32LlOps<'a> {
    action: &'a HotkeyAction,
    trigger_held: &'a AtomicBool,
}

impl LlLoopOps for Win32LlOps<'_> {
    fn start_timer(&mut self) -> Option<NonZeroUsize> {
        // SAFETY: Thread timer (`HWND::default()`) returns 0 on failure.
        NonZeroUsize::new(unsafe { SetTimer(None, 0, DESKTOP_WATCH_MS, None) })
    }
    fn kill_timer(&mut self, id: NonZeroUsize) {
        // SAFETY: `id` was returned by `SetTimer(None, ...)` on this thread.
        let _ = unsafe { KillTimer(None, id.get()) };
    }
    fn clear_trigger_held(&mut self) {
        self.trigger_held.store(false, Ordering::Release);
    }
    fn reset_tls(&mut self) {
        let _ = with_ll_state(|s| s.set_pressed(false));
    }
    fn emit(&mut self, ev: HoldEvent) {
        match (self.action, ev) {
            (HotkeyAction::Trigger(f), HoldEvent::Press) => f(),
            (HotkeyAction::Hold(f), ev) => f(ev),
            _ => {}
        }
    }
}

fn run_rctrl_hook_loop(
    thread_id: u32,
    ready_tx: mpsc::SyncSender<Result<u32, String>>,
    thread_stop: StopToken,
    action: HotkeyAction,
    worker_held: Arc<AtomicBool>,
) {
    LL_HOOK_STATE.with(|cell| {
        *cell.borrow_mut() = Some(LlHookState {
            thread_id,
            pressed: false,
            trigger_held: Arc::clone(&worker_held),
        });
    });

    // SAFETY: Global `WH_KEYBOARD_LL` hook serviced by this thread's `GetMessageW` loop.
    let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) } {
        Ok(h) => h,
        Err(err) => {
            LL_HOOK_STATE.with(|cell| *cell.borrow_mut() = None);
            worker_held.store(false, Ordering::Release);
            let _ = ready_tx.send(Err(format!(
                "Could not install keyboard hook for \"rctrl\": {err} (try --hotkey with a key chord)."
            )));
            return;
        }
    };

    let _ = ready_tx.send(Ok(thread_id));
    let mut loop_state = LlLoopState::default();
    let mut ops = Win32LlOps {
        action: &action,
        trigger_held: &worker_held,
    };
    let mut msg = MSG::default();

    while !thread_stop.is_stopped() {
        // SAFETY: Blocks on this thread's own message queue; `WM_QUIT` returns 0.
        if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
            break;
        }
        let stopped = thread_stop.is_stopped();
        match msg.message {
            WM_APP_HOOK_EVENT if msg.wParam.0 == HOOK_EVENT_DOWN => {
                loop_state.on_down(stopped, &mut ops);
            }
            WM_APP_HOOK_EVENT if msg.wParam.0 == HOOK_EVENT_UP => {
                loop_state.on_up(stopped, &mut ops);
            }
            WM_TIMER => {
                let tls_pressed = with_ll_state(|s| s.pressed).unwrap_or(false);
                loop_state.on_timer(
                    msg.wParam.0,
                    stopped,
                    tls_pressed,
                    is_input_desktop_accessible(),
                    &mut ops,
                );
            }
            _ => {}
        }
    }

    loop_state.clear_timer(&mut ops);
    // SAFETY: Unregisters the hook installed above before clearing TLS state.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
    worker_held.store(false, Ordering::Release);
    LL_HOOK_STATE.with(|cell| *cell.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn parses_standard_and_function_key_chords() {
        let ctrl_alt_r = parse_hotkey("ctrl+alt+r").expect("valid ctrl+alt+r");
        assert_eq!(
            ctrl_alt_r.modifiers,
            MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0
        );
        assert_eq!(ctrl_alt_r.vk, u32::from(b'R'));

        let f11 = parse_hotkey("Ctrl + Shift + F11").expect("valid ctrl+shift+f11");
        assert_eq!(f11.modifiers, MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0);
        assert_eq!(f11.vk, 0x7A);

        let win_num = parse_hotkey("win+alt+9").expect("valid win+alt+9");
        assert_eq!(win_num.modifiers, MOD_WIN.0 | MOD_ALT.0 | MOD_NOREPEAT.0);
        assert_eq!(win_num.vk, u32::from(b'9'));

        let pause = parse_hotkey("ctrl+alt+pause").expect("valid ctrl+alt+pause");
        assert_eq!(pause.vk, 0x13);
        let ins = parse_hotkey("shift+insert").expect("valid shift+insert");
        assert_eq!(ins.vk, 0x2D);
    }

    #[test]
    fn hotkey_hold_mode_fires_press_then_release_on_wm_hotkey() {
        let (tx, rx) = mpsc::channel::<HoldEvent>();
        let stop = StopToken::new();

        if let Ok(handle) = HotkeyHandle::start_hold_checked(
            "ctrl+alt+shift+f11".to_string(),
            stop,
            Box::new(move |ev| {
                let _ = tx.send(ev);
            }),
        ) {
            let tid = handle.thread_id().expect("registered hotkey thread id");
            // SAFETY: `tid` is our active hotkey message-loop thread; posting `WM_HOTKEY` twice
            // verifies both press/release and that consecutive triggers are not drained.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(HOTKEY_ID as usize), LPARAM(0));
                let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(HOTKEY_ID as usize), LPARAM(0));
            }
            for _ in 0..2 {
                assert_eq!(
                    rx.recv_timeout(Duration::from_millis(500)),
                    Ok(HoldEvent::Press)
                );
                assert_eq!(
                    rx.recv_timeout(Duration::from_millis(500)),
                    Ok(HoldEvent::Release)
                );
            }
            handle.stop_and_join();
        }
    }

    #[test]
    fn bare_hotkey_hold_updates_trigger_held_and_blocks_guarded_enter_until_released() {
        use std::num::{NonZeroIsize, NonZeroU32};

        // 1. Real RegisterHotKey thread for a bare key (`f13`) must drive `handle.trigger_held()`.
        let (tx, rx) = mpsc::channel::<(HoldEvent, bool)>();
        let stop = StopToken::new();
        let observed_held = Arc::new(std::sync::OnceLock::<Arc<AtomicBool>>::new());
        let observed_cb = Arc::clone(&observed_held);

        if let Ok(handle) = HotkeyHandle::start_hold_checked(
            "f13".to_string(),
            stop,
            Box::new(move |ev| {
                let flag = observed_cb
                    .get()
                    .map(|f| f.load(Ordering::Acquire))
                    .unwrap_or(false);
                let _ = tx.send((ev, flag));
            }),
        ) {
            let _ = observed_held.set(handle.trigger_held());
            let tid = handle.thread_id().expect("registered bare hotkey thread");
            // SAFETY: Posts synthetic `WM_HOTKEY` to our own active hotkey thread.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(HOTKEY_ID as usize), LPARAM(0));
            }
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(500)),
                Ok((HoldEvent::Press, true))
            );
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(500)),
                Ok((HoldEvent::Release, false))
            );
            assert!(!handle.trigger_held().load(Ordering::Acquire));
            handle.stop_and_join();
        }

        // 2. Direct wiring: `run_chord_hold_cycle` drives `trigger_held` passed to
        //    `inject_enter_guarded_with`, delaying utterance 1 Enter until bare-key release.
        let held = Arc::new(AtomicBool::new(false));
        let key_down = Arc::new(AtomicBool::new(true));
        let cycle_held = Arc::clone(&held);
        let cycle_key = Arc::clone(&key_down);
        let stop = StopToken::new();
        let cycle_stop = stop.clone();
        let (press_tx, press_rx) = mpsc::sync_channel(1);
        let (rel_tx, rel_rx) = mpsc::sync_channel(1);

        let holder = thread::spawn(move || {
            run_chord_hold_cycle(
                &cycle_stop,
                &cycle_held,
                Duration::from_millis(5),
                || cycle_key.load(Ordering::Acquire),
                &|ev| match ev {
                    HoldEvent::Press => {
                        let _ = press_tx.send(());
                    }
                    HoldEvent::Release => {
                        let _ = rel_tx.send(());
                    }
                    HoldEvent::Cancel => {}
                },
            );
        });

        press_rx
            .recv_timeout(Duration::from_millis(500))
            .expect("Press emitted");
        assert!(held.load(Ordering::Acquire));

        let target = crate::inject::TargetIdentity {
            top_hwnd: NonZeroIsize::new(1).unwrap(),
            pid: NonZeroU32::new(1).unwrap(),
            focus_hwnd: NonZeroIsize::new(2).unwrap(),
        };
        let enter_held = Arc::clone(&held);
        let enter_stop = stop.clone();
        let enter_sent = Arc::new(AtomicBool::new(false));
        let enter_sent_out = Arc::clone(&enter_sent);
        let enter_worker = thread::spawn(move || {
            crate::inject::inject_enter_guarded_with(
                target,
                crate::inject::StopSignals {
                    app: &enter_stop,
                    utterance: None,
                },
                Duration::ZERO,
                Duration::from_millis(5),
                &enter_held,
                || false,
                || Ok(target),
                |inputs| {
                    assert!(
                        !enter_held.load(Ordering::Acquire),
                        "Enter must wait until bare-key hold clears trigger_held"
                    );
                    enter_sent_out.store(true, Ordering::Release);
                    inputs.len() as u32
                },
            )
        });

        thread::sleep(Duration::from_millis(40));
        assert!(
            !enter_sent.load(Ordering::Acquire),
            "Enter must not fire while bare hotkey is still held"
        );
        key_down.store(false, Ordering::Release);
        rel_rx
            .recv_timeout(Duration::from_millis(500))
            .expect("Release emitted");
        holder.join().unwrap();
        assert_eq!(enter_worker.join().unwrap(), Ok(()));
        assert!(enter_sent.load(Ordering::Acquire));
    }

    #[test]
    fn hotkey_hold_mode_skips_release_when_stopped_during_press() {
        let (tx, rx) = mpsc::channel::<HoldEvent>();
        let stop = StopToken::new();
        let stop_on_press = stop.clone();

        if let Ok(handle) = HotkeyHandle::start_hold_checked(
            "ctrl+alt+shift+f10".to_string(),
            stop,
            Box::new(move |ev| {
                if ev == HoldEvent::Press {
                    stop_on_press.stop();
                }
                let _ = tx.send(ev);
            }),
        ) {
            let tid = handle.thread_id().expect("registered hotkey thread id");
            // SAFETY: Posts a single synthetic `WM_HOTKEY` to our active hotkey thread.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(HOTKEY_ID as usize), LPARAM(0));
            }
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(500)),
                Ok(HoldEvent::Press)
            );
            handle.stop_and_join();
        }

        assert!(
            rx.try_recv().is_err(),
            "HoldEvent::Release must not fire after stop"
        );
    }

    #[test]
    fn parse_hotkey_trigger_accepts_standalone_rctrl_and_rejects_combos_or_aliases() {
        assert_eq!(
            parse_hotkey_trigger("rctrl"),
            Some(HotkeyTrigger::RightCtrl)
        );
        assert_eq!(
            parse_hotkey_trigger(" RCTRL "),
            Some(HotkeyTrigger::RightCtrl)
        );
        assert!(matches!(
            parse_hotkey_trigger("ctrl+shift+f9"),
            Some(HotkeyTrigger::Chord(_))
        ));
        for bad in [
            "rightctrl",
            "rcontrol",
            "alt+rctrl",
            "ctrl+rctrl",
            "rctrl+a",
        ] {
            assert_eq!(parse_hotkey_trigger(bad), None, "must reject {bad:?}");
        }
    }

    #[test]
    fn is_rctrl_hook_event_matches_extended_0x1d_and_excludes_lctrl_hanja106_and_injected() {
        let ext = LLKHF_EXTENDED.0;
        let inj = LLKHF_INJECTED.0;
        // US/103 VK_RCONTROL, kbd101a VK_HANJA, kbd101b VK_HANGUL all send scanCode=0x1D + E0.
        assert!(is_rctrl_hook_event(0x1D, ext));
        assert!(is_rctrl_hook_event(0x1D, ext | 0x80)); // LLKHF_UP still identifies the key
                                                        // Left Ctrl (0x1D without E0), 106-key dedicated Hanja (0xF1), injected, and other keys.
        assert!(!is_rctrl_hook_event(0x1D, 0));
        assert!(!is_rctrl_hook_event(0xF1, 0));
        assert!(!is_rctrl_hook_event(0xF1, ext));
        assert!(!is_rctrl_hook_event(0x1D, ext | inj));
        assert!(!is_rctrl_hook_event(0x38, ext)); // Right Alt
    }

    #[test]
    fn ll_hook_state_deduplicates_repeats_passes_orphan_up_and_resets_on_rollback() {
        let held = Arc::new(AtomicBool::new(false));
        let mut state = LlHookState {
            thread_id: 42,
            pressed: false,
            trigger_held: Arc::clone(&held),
        };
        let ext = LLKHF_EXTENDED.0;

        // Orphan Up before Down must pass through untouched so existing Ctrl state releases.
        assert_eq!(
            state.on_key_message(WM_KEYUP, 0x1D, ext),
            HookDecision::Pass
        );
        assert!(!held.load(Ordering::Acquire));

        // Initial Down swallows and posts once; OS key repeats swallow silently.
        assert_eq!(
            state.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(42, HOOK_EVENT_DOWN)
        );
        assert!(held.load(Ordering::Acquire));
        assert_eq!(
            state.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Swallow
        );
        assert_eq!(
            state.on_key_message(WM_SYSKEYDOWN, 0x1D, ext),
            HookDecision::Swallow
        );

        // Matching Up swallows and posts once; subsequent orphan Up passes.
        assert_eq!(
            state.on_key_message(WM_SYSKEYUP, 0x1D, ext),
            HookDecision::Post(42, HOOK_EVENT_UP)
        );
        assert!(!held.load(Ordering::Acquire));
        assert_eq!(
            state.on_key_message(WM_KEYUP, 0x1D, ext),
            HookDecision::Pass
        );

        // Rollback on Down PostThreadMessageW failure clears both pressed and trigger_held.
        let _ = state.on_key_message(WM_KEYDOWN, 0x1D, ext);
        state.set_pressed(false);
        assert!(!state.pressed);
        assert!(!held.load(Ordering::Acquire));
    }

    #[test]
    fn ll_loop_state_recovers_desktop_loss_repeats_toggle_and_set_timer_fail() {
        struct FakeOps {
            next_timer: usize,
            fail_timer: bool,
            killed: Vec<usize>,
            hook: LlHookState,
            events: Vec<HoldEvent>,
            toggles: usize,
            toggle_mode: bool,
        }
        impl LlLoopOps for FakeOps {
            fn start_timer(&mut self) -> Option<NonZeroUsize> {
                if self.fail_timer {
                    return None;
                }
                let id = NonZeroUsize::new(self.next_timer);
                self.next_timer += 1;
                id
            }
            fn kill_timer(&mut self, id: NonZeroUsize) {
                self.killed.push(id.get());
            }
            fn clear_trigger_held(&mut self) {
                self.hook.trigger_held.store(false, Ordering::Release);
            }
            fn reset_tls(&mut self) {
                self.hook.set_pressed(false);
            }
            fn emit(&mut self, ev: HoldEvent) {
                if self.toggle_mode {
                    if ev == HoldEvent::Press {
                        self.toggles += 1;
                    }
                } else {
                    self.events.push(ev);
                }
            }
        }

        let ext = LLKHF_EXTENDED.0;
        let held = Arc::new(AtomicBool::new(false));
        let mut ops = FakeOps {
            next_timer: 1,
            fail_timer: true,
            killed: Vec::new(),
            hook: LlHookState {
                thread_id: 1,
                pressed: false,
                trigger_held: Arc::clone(&held),
            },
            events: Vec::new(),
            toggles: 0,
            toggle_mode: false,
        };
        let mut ls = LlLoopState::default();

        // B1: SetTimer failure (None) refuses to start recording and resets TLS state.
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_DOWN)
        );
        ls.on_down(false, &mut ops);
        assert!(!ops.hook.pressed);
        assert!(!held.load(Ordering::Acquire));
        assert!(!ls.down_active);
        assert!(ops.events.is_empty());

        // B3 (Hold): Desktop loss -> Cancel once -> timer killed, TLS pressed stays true.
        // Even if a normal tick fires before a delayed/slow repeat Down (>200ms repeat interval),
        // repeat Downs stay swallowed and NEVER emit a second Press or Release; physical Up resets.
        ops.fail_timer = false;
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_DOWN)
        );
        ls.on_down(false, &mut ops);
        let t1 = ls.active_timer_id.unwrap().get();
        // Stale timer ID is ignored.
        ls.on_timer(t1 + 99, false, true, false, &mut ops);
        assert!(ls.down_active);
        // Secure desktop -> Cancel once, timer killed, trigger_held cleared, pressed stays true.
        ls.on_timer(t1, false, ops.hook.pressed, false, &mut ops);
        assert_eq!(ops.events, vec![HoldEvent::Press, HoldEvent::Cancel]);
        assert!(!ls.down_active);
        assert!(ops.hook.pressed);
        assert!(!held.load(Ordering::Acquire));
        assert!(ops.killed.contains(&t1));
        // Sequence: disconnect -> normal tick arrives FIRST -> delayed repeat Down -> physical Up.
        ls.on_timer(t1, false, ops.hook.pressed, true, &mut ops);
        assert!(ops.hook.pressed);
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Swallow
        );
        assert_eq!(
            ops.hook.on_key_message(WM_KEYUP, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_UP)
        );
        ls.on_up(false, &mut ops);
        assert!(!ops.hook.pressed);
        assert_eq!(ops.events, vec![HoldEvent::Press, HoldEvent::Cancel]);
        ops.events.clear();

        // Next fresh press after physical Up works normally.
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_DOWN)
        );
        ls.on_down(false, &mut ops);
        // Missed Up post followed by immediate re-press emits Release before new Press.
        ls.on_down(false, &mut ops);
        assert_eq!(
            ops.events,
            vec![HoldEvent::Press, HoldEvent::Release, HoldEvent::Press]
        );
        ops.events.clear();

        // Missed Up recovered on timer tick when TLS pressed is already false.
        let t_cur = ls.active_timer_id.unwrap().get();
        ops.hook.set_pressed(false);
        ls.on_timer(t_cur, false, false, true, &mut ops);
        assert_eq!(ops.events, vec![HoldEvent::Release]);
        ops.events.clear();

        // Stop flag suppresses Down callbacks.
        ls.on_down(true, &mut ops);
        assert!(ops.events.is_empty());

        // B3 (Toggle): disconnect -> normal tick FIRST -> delayed repeat Down -> physical Up
        // must NOT fire Toggle #2; subsequent fresh press fires Toggle #2 cleanly.
        ops.toggle_mode = true;
        ops.hook.set_pressed(false);
        let mut toggle_ls = LlLoopState::default();
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_DOWN)
        );
        toggle_ls.on_down(false, &mut ops);
        assert_eq!(ops.toggles, 1);
        let tt = toggle_ls.active_timer_id.unwrap().get();
        toggle_ls.on_timer(tt, false, ops.hook.pressed, false, &mut ops);
        // Normal tick arrives before delayed repeat Down -> pressed stays true, repeat swallowed.
        toggle_ls.on_timer(tt, false, ops.hook.pressed, true, &mut ops);
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Swallow
        );
        assert_eq!(ops.toggles, 1);
        // Physical Up clears recovery without toggling; next fresh press toggles #2.
        assert_eq!(
            ops.hook.on_key_message(WM_KEYUP, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_UP)
        );
        toggle_ls.on_up(false, &mut ops);
        assert!(!ops.hook.pressed);
        assert_eq!(ops.toggles, 1);
        assert_eq!(
            ops.hook.on_key_message(WM_KEYDOWN, 0x1D, ext),
            HookDecision::Post(1, HOOK_EVENT_DOWN)
        );
        toggle_ls.on_down(false, &mut ops);
        assert_eq!(ops.toggles, 2);
    }

    #[test]
    fn rctrl_hook_thread_installs_dispatches_internal_queue_and_shuts_down_under_500ms() {
        let (tx, rx) = mpsc::channel::<HoldEvent>();
        let stop = StopToken::new();
        let handle = HotkeyHandle::start_hold_checked(
            "rctrl".to_string(),
            stop,
            Box::new(move |ev| {
                let _ = tx.send(ev);
            }),
        )
        .expect("WH_KEYBOARD_LL hook installs cleanly");
        let trigger_held = handle.trigger_held();

        let tid = handle.thread_id().expect("hook thread id");
        // SAFETY: Posts synthetic internal queue events to our own hook thread (tests message-loop
        // dispatch & <500ms teardown without injecting OS keyboard input).
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_HOOK_EVENT, WPARAM(HOOK_EVENT_DOWN), LPARAM(0));
            let _ = PostThreadMessageW(tid, WM_APP_HOOK_EVENT, WPARAM(HOOK_EVENT_UP), LPARAM(0));
        }
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)),
            Ok(HoldEvent::Press)
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)),
            Ok(HoldEvent::Release)
        );

        // Verify shutdown clears `trigger_held` and skips Release while `down_active` is true.
        trigger_held.store(true, Ordering::Release);
        // SAFETY: Posts a single internal Down message to our active hook thread prior to shutdown.
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_HOOK_EVENT, WPARAM(HOOK_EVENT_DOWN), LPARAM(0));
        }
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)),
            Ok(HoldEvent::Press)
        );

        let started = Instant::now();
        handle.stop_and_join();
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "rctrl hook thread exceeded 500ms shutdown budget"
        );
        assert!(!trigger_held.load(Ordering::Acquire));
        assert!(
            rx.try_recv().is_err(),
            "Release must not fire during shutdown while key is held"
        );
    }

    #[test]
    fn rejects_invalid_hotkey_specs() {
        assert_eq!(parse_hotkey(""), None);
        assert_eq!(parse_hotkey("ctrl+alt"), None);
        assert_eq!(parse_hotkey("ctrl+boguskey"), None);
        assert_eq!(parse_hotkey("ctrl+f25"), None);
        assert_eq!(parse_hotkey("ctrl+a+b"), None);
        assert_eq!(parse_hotkey("space+enter"), None);
    }

    #[test]
    fn hotkey_thread_dispatches_wm_hotkey_and_shuts_down_under_500ms() {
        let failed = Arc::new(AtomicBool::new(false));
        let failed_clone = failed.clone();
        let (tx, rx) = mpsc::channel::<()>();
        let stop = StopToken::new();

        // Use an unlikely chord so this test runs cleanly without colliding with user apps.
        let handle = HotkeyHandle::start(
            "ctrl+alt+shift+f12".to_string(),
            stop,
            Box::new(move || {
                let _ = tx.send(());
            }),
            Box::new(move || {
                failed_clone.store(true, Ordering::Release);
            }),
        );

        if let Some(tid) = handle.thread_id() {
            assert!(!failed.load(Ordering::Acquire));
            // SAFETY: `tid` is our active hotkey message-loop thread; posting `WM_HOTKEY` with
            // `HOTKEY_ID` tests the exact message-loop dispatch path without touching focus.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_HOTKEY, WPARAM(HOTKEY_ID as usize), LPARAM(0));
            }
            assert!(
                rx.recv_timeout(std::time::Duration::from_millis(500))
                    .is_ok(),
                "expected WM_HOTKEY callback within 500ms"
            );
        }

        let started = Instant::now();
        handle.stop_and_join();
        let elapsed = started.elapsed();
        assert!(
            elapsed.as_millis() < 500,
            "hotkey thread took {}ms to exit (limit 500ms)",
            elapsed.as_millis()
        );
    }
}

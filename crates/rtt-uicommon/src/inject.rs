//! Windows text injection via chunked `SendInput(KEYEVENTF_UNICODE)` + foreground target identity
//! verification + lock-free console `Ctrl+C` guard (Path A, `docs/dictate-plan.md` v5).

use std::num::{NonZeroIsize, NonZeroU32};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use windows::core::BOOL;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, SetForegroundWindow, ShowWindowAsync, GUITHREADINFO, SW_RESTORE,
};

/// UTF-16 code units sent per `SendInput` batch (empirically verified in Phase 0 against
/// Windows Terminal up to 6,000 UTF-16 units without overflowing the Win32 input queue).
pub const DEFAULT_UNICODE_CHUNK_CHARS: usize = 32;

const CHUNK_PACING_DELAY: Duration = Duration::from_millis(10);
const MODIFIER_POLL_INTERVAL: Duration = Duration::from_millis(10);
const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Error returned when text injection is cancelled or fails safely without partial submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InjectError {
    /// Shutdown (`Ctrl+C` or `StopToken`) cancelled delivery before or during injection.
    Cancelled,
    /// Delivery failed or was safely aborted (e.g. target window changed, newline, UIPI block).
    Failed(String),
}

impl std::fmt::Display for InjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

/// Like [`InjectError`], but also reports whether the target may already hold part of the input.
///
/// `Display` prints only the cause; callers word the `partial` consequence themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InjectDeliveryError {
    /// Cancelled by app stop, per-utterance stop, or console Ctrl+C.
    /// `partial` is `true` if one or more SendInput events were already queued before cancel.
    Cancelled {
        /// Whether any input event was already queued.
        partial: bool,
    },
    /// Delivery failed. `partial` is `true` if one or more SendInput events were already
    /// queued to the target before failure (including batch > 0 or partial SendInput 1..n-1).
    Failed {
        /// Human-readable cause.
        reason: String,
        /// Whether any input event was already queued.
        partial: bool,
    },
}

impl std::fmt::Display for InjectDeliveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled { .. } => f.write_str("cancelled"),
            Self::Failed { reason, .. } => f.write_str(reason),
        }
    }
}

impl From<InjectDeliveryError> for InjectError {
    fn from(err: InjectDeliveryError) -> Self {
        match err {
            InjectDeliveryError::Cancelled { .. } => Self::Cancelled,
            InjectDeliveryError::Failed { reason, .. } => Self::Failed(reason),
        }
    }
}

/// Non-zero Win32 target window identity captured when recording stops.
///
/// Captures top-level foreground HWND, owning PID, and thread focus HWND (`GetGUIThreadInfo`).
/// Query failures return `Err` rather than normalizing to `0` so two failed queries never match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetIdentity {
    /// Foreground top-level window handle.
    pub top_hwnd: NonZeroIsize,
    /// Process ID owning `top_hwnd`.
    pub pid: NonZeroU32,
    /// Focused child/input window handle reported by `GetGUIThreadInfo`.
    pub focus_hwnd: NonZeroIsize,
}

impl TargetIdentity {
    /// Captures the currently focused foreground window and its focused child handle.
    pub fn capture() -> Result<Self, String> {
        // SAFETY: `GetForegroundWindow` has no preconditions and returns a handle or null.
        let top = unsafe { GetForegroundWindow() };
        let top_hwnd = NonZeroIsize::new(top.0 as isize)
            .ok_or_else(|| "No foreground window is focused".to_string())?;

        let mut pid_raw: u32 = 0;
        // SAFETY: `top` is non-null and `pid_raw` is a valid out pointer.
        let tid = unsafe { GetWindowThreadProcessId(top, Some(&mut pid_raw)) };
        if tid == 0 {
            return Err("Could not query foreground window thread".to_string());
        }
        let pid = NonZeroU32::new(pid_raw)
            .ok_or_else(|| "Could not query foreground window process".to_string())?;

        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `gti.cbSize` is initialized to the exact `GUITHREADINFO` struct size.
        if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_err() {
            return Err("Could not query focused control for foreground window".to_string());
        }
        let focus_hwnd = NonZeroIsize::new(gti.hwndFocus.0 as isize)
            .ok_or_else(|| "Foreground window has no focused input control".to_string())?;

        Ok(Self {
            top_hwnd,
            pid,
            focus_hwnd,
        })
    }
}

/// Options controlling text injection into the foreground window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InjectOptions {
    /// When `true`, sends `Enter` strictly after all text characters are queued.
    pub submit: bool,
}

fn vk_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Splits `text` into paced `SendInput(KEYEVENTF_UNICODE)` batches of at most `chunk_chars`
/// UTF-16 code units, keeping surrogate pairs atomic (`[hi_down, lo_down, hi_up, lo_up]`).
#[must_use]
pub fn build_unicode_batches(text: &str, chunk_chars: usize) -> Vec<Vec<INPUT>> {
    let limit = chunk_chars.max(2);
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut batches = Vec::new();
    let mut i = 0;

    while i < units.len() {
        let mut batch = Vec::with_capacity(limit * 2);
        let mut taken = 0;
        while i < units.len() && taken < limit {
            let u = units[i];
            let is_high = (0xD800..=0xDBFF).contains(&u);
            let next_is_low = units
                .get(i + 1)
                .is_some_and(|lo| (0xDC00..=0xDFFF).contains(lo));
            if is_high && next_is_low {
                if taken + 2 > limit && taken > 0 {
                    break;
                }
                let lo = units[i + 1];
                batch.push(unicode_input(u, KEYBD_EVENT_FLAGS(0)));
                batch.push(unicode_input(lo, KEYBD_EVENT_FLAGS(0)));
                batch.push(unicode_input(u, KEYEVENTF_KEYUP));
                batch.push(unicode_input(lo, KEYEVENTF_KEYUP));
                i += 2;
                taken += 2;
            } else {
                batch.push(unicode_input(u, KEYBD_EVENT_FLAGS(0)));
                batch.push(unicode_input(u, KEYEVENTF_KEYUP));
                i += 1;
                taken += 1;
            }
        }
        batches.push(batch);
    }

    batches
}

/// Splits `count` `Backspace` presses into batches of at most `chunk_chars` presses (at least 1),
/// each press being a key-down and key-up event.
#[must_use]
pub fn build_backspace_batches(count: usize, chunk_chars: usize) -> Vec<Vec<INPUT>> {
    let limit = chunk_chars.max(1);
    let press = [
        vk_input(VK_BACK, KEYBD_EVENT_FLAGS(0)),
        vk_input(VK_BACK, KEYEVENTF_KEYUP),
    ];
    (0..count)
        .step_by(limit)
        .map(|start| press.repeat(limit.min(count - start)))
        .collect()
}

/// Builds the 2 Win32 keyboard input events for pressing and releasing `Enter`.
#[must_use]
pub fn build_enter_inputs() -> [INPUT; 2] {
    [
        vk_input(VK_RETURN, KEYBD_EVENT_FLAGS(0)),
        vk_input(VK_RETURN, KEYEVENTF_KEYUP),
    ]
}

fn any_modifier_held() -> bool {
    const MODS: [VIRTUAL_KEY; 5] = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    MODS.iter().any(|vk| {
        // SAFETY: `GetAsyncKeyState` is a stateless query of current physical key state.
        let state = unsafe { GetAsyncKeyState(i32::from(vk.0)) };
        (state as u16 & 0x8000) != 0
    })
}

/// Queues `inputs` and returns how many events Windows accepted.
fn send_inputs(inputs: &[INPUT]) -> u32 {
    let size = std::mem::size_of::<INPUT>() as i32;
    // SAFETY: `inputs` is a valid contiguous slice of initialized Win32 `INPUT` structs.
    unsafe { SendInput(inputs, size) }
}

/// Stop signals for one delivery: the whole app, plus optionally just this utterance.
#[derive(Clone, Copy)]
pub(crate) struct StopSignals<'a> {
    pub(crate) app: &'a StopToken,
    pub(crate) utterance: Option<&'a StopToken>,
}

impl StopSignals<'_> {
    fn requested(&self) -> bool {
        is_shutdown_requested(self.app) || self.utterance.is_some_and(StopToken::is_stopped)
    }
}

fn ensure_ready_with(
    target: TargetIdentity,
    stops: StopSignals<'_>,
    any_sent: bool,
    capture_target: &mut impl FnMut() -> Result<TargetIdentity, String>,
) -> Result<(), InjectDeliveryError> {
    if stops.requested() {
        return Err(InjectDeliveryError::Cancelled { partial: any_sent });
    }
    let failed = |reason| InjectDeliveryError::Failed {
        reason,
        partial: any_sent,
    };
    if capture_target().map_err(failed)? != target {
        return Err(failed(
            "Focused window changed before text delivery".to_string(),
        ));
    }
    Ok(())
}

/// Waits without timeout until physically held modifier keys release so back-to-back PTT does
/// not drop a completed utterance, aborting immediately on shutdown or target focus change.
fn wait_for_modifiers_released_with(
    target: TargetIdentity,
    stops: StopSignals<'_>,
    any_sent: bool,
    poll_interval: Duration,
    is_modifier_held: &mut impl FnMut() -> bool,
    capture_target: &mut impl FnMut() -> Result<TargetIdentity, String>,
) -> Result<(), InjectDeliveryError> {
    while is_modifier_held() {
        ensure_ready_with(target, stops, any_sent, capture_target)?;
        if !poll_interval.is_zero() {
            thread::sleep(poll_interval);
        }
    }
    ensure_ready_with(target, stops, any_sent, capture_target)
}

/// Waits until `target` is ready, then sends one batch exactly once. `any_sent` becomes `true`
/// as soon as Windows accepts any event, including on a short `SendInput` count.
#[allow(clippy::too_many_arguments)]
fn deliver_batch_with(
    inputs: &[INPUT],
    target: TargetIdentity,
    stops: StopSignals<'_>,
    any_sent: &mut bool,
    mod_poll: Duration,
    is_held: &mut impl FnMut() -> bool,
    capture_target: &mut impl FnMut() -> Result<TargetIdentity, String>,
    send_fn: &mut impl FnMut(&[INPUT]) -> u32,
) -> Result<(), InjectDeliveryError> {
    wait_for_modifiers_released_with(target, stops, *any_sent, mod_poll, is_held, capture_target)?;
    let expected = inputs.len() as u32;
    let sent = send_fn(inputs);
    *any_sent |= sent > 0;
    if sent == expected {
        return Ok(());
    }
    Err(InjectDeliveryError::Failed {
        reason: format!(
            "SendInput delivered {sent}/{expected} events (target window may be elevated)"
        ),
        partial: *any_sent,
    })
}

/// Sends `batches` in order with `pacing` between them, stopping at the first error. `partial` in
/// that error covers every batch, not just the failing one.
#[allow(clippy::too_many_arguments)]
fn deliver_batches_with(
    batches: &[Vec<INPUT>],
    target: TargetIdentity,
    stops: StopSignals<'_>,
    pacing: Duration,
    mod_poll: Duration,
    mut is_held: impl FnMut() -> bool,
    mut capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    mut send_fn: impl FnMut(&[INPUT]) -> u32,
) -> Result<(), InjectDeliveryError> {
    let mut any_sent = false;
    for (idx, batch) in batches.iter().enumerate() {
        if idx > 0 && !pacing.is_zero() {
            thread::sleep(pacing);
        }
        deliver_batch_with(
            batch,
            target,
            stops,
            &mut any_sent,
            mod_poll,
            &mut is_held,
            &mut capture_target,
            &mut send_fn,
        )?;
    }
    Ok(())
}

fn reject_line_breaks(text: &str) -> Result<(), InjectDeliveryError> {
    if text.contains('\r') || text.contains('\n') {
        return Err(InjectDeliveryError::Failed {
            reason: "Transcribed text contains line breaks; skipped injection".to_string(),
            partial: false,
        });
    }
    Ok(())
}

fn is_input_held(
    is_modifier_held: &mut impl FnMut() -> bool,
    trigger_held: Option<&AtomicBool>,
) -> bool {
    is_modifier_held() || trigger_held.is_some_and(|f| f.load(Ordering::Acquire))
}

#[allow(clippy::too_many_arguments)]
fn inject_text_with(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stops: StopSignals<'_>,
    pacing: Duration,
    mod_poll: Duration,
    trigger_held: Option<&AtomicBool>,
    mut is_modifier_held: impl FnMut() -> bool,
    capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    send_fn: impl FnMut(&[INPUT]) -> u32,
) -> Result<(), InjectDeliveryError> {
    if text.is_empty() {
        return Ok(());
    }
    reject_line_breaks(text)?;

    let mut batches = build_unicode_batches(text, DEFAULT_UNICODE_CHUNK_CHARS);
    if opts.submit {
        batches.push(build_enter_inputs().to_vec());
    }
    deliver_batches_with(
        &batches,
        target,
        stops,
        pacing,
        mod_poll,
        || is_input_held(&mut is_modifier_held, trigger_held),
        capture_target,
        send_fn,
    )
}

#[allow(clippy::too_many_arguments)]
fn inject_live_revision_with(
    backspaces: usize,
    text: &str,
    target: TargetIdentity,
    stops: StopSignals<'_>,
    pacing: Duration,
    mod_poll: Duration,
    is_modifier_held: impl FnMut() -> bool,
    capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    send_fn: impl FnMut(&[INPUT]) -> u32,
) -> Result<(), InjectDeliveryError> {
    // Checked before building batches, so rejected text never costs the user a deletion.
    reject_line_breaks(text)?;
    let mut batches = build_backspace_batches(backspaces, DEFAULT_UNICODE_CHUNK_CHARS);
    batches.extend(build_unicode_batches(text, DEFAULT_UNICODE_CHUNK_CHARS));
    deliver_batches_with(
        &batches,
        target,
        stops,
        pacing,
        mod_poll,
        is_modifier_held,
        capture_target,
        send_fn,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn inject_enter_guarded_with(
    target: TargetIdentity,
    stops: StopSignals<'_>,
    pacing: Duration,
    mod_poll: Duration,
    trigger_held: &AtomicBool,
    mut is_modifier_held: impl FnMut() -> bool,
    mut capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    mut send_fn: impl FnMut(&[INPUT]) -> u32,
) -> Result<(), InjectDeliveryError> {
    if !pacing.is_zero() {
        thread::sleep(pacing);
    }
    deliver_batch_with(
        &build_enter_inputs(),
        target,
        stops,
        &mut false,
        mod_poll,
        &mut || is_input_held(&mut is_modifier_held, Some(trigger_held)),
        &mut capture_target,
        &mut send_fn,
    )
}

fn inject_text_live(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stops: StopSignals<'_>,
    trigger_held: Option<&AtomicBool>,
) -> Result<(), InjectDeliveryError> {
    inject_text_with(
        text,
        target,
        opts,
        stops,
        CHUNK_PACING_DELAY,
        MODIFIER_POLL_INTERVAL,
        trigger_held,
        any_modifier_held,
        TargetIdentity::capture,
        send_inputs,
    )
}

/// Injects `text` into `target` via chunked `SendInput(KEYEVENTF_UNICODE)` without touching the
/// Windows clipboard.
///
/// Rejects raw CR/LF regardless of `opts.submit` to prevent unintended line-by-line execution.
/// Partial `SendInput` delivery fails immediately without retrying or sending `Enter`.
pub fn inject_text(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stop: &StopToken,
) -> Result<(), InjectError> {
    let stops = StopSignals {
        app: stop,
        utterance: None,
    };
    inject_text_live(text, target, opts, stops, None).map_err(InjectError::from)
}

/// Same as [`inject_text`], plus waits while a swallowed push-to-talk trigger key (`trigger_held`,
/// e.g. `rctrl`) is physically held so utterance 1 does not interleave with utterance 2.
pub fn inject_text_guarded(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stop: &StopToken,
    trigger_held: &AtomicBool,
) -> Result<(), InjectError> {
    inject_text_guarded_detailed(text, target, opts, stop, trigger_held).map_err(InjectError::from)
}

/// Same as [`inject_text_guarded`], but the error reports whether `target` may already hold part
/// of the text.
pub fn inject_text_guarded_detailed(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stop: &StopToken,
    trigger_held: &AtomicBool,
) -> Result<(), InjectDeliveryError> {
    let stops = StopSignals {
        app: stop,
        utterance: None,
    };
    inject_text_live(text, target, opts, stops, Some(trigger_held))
}

/// Injects one piece of a still-running utterance, never sending `Enter`. Same as
/// [`inject_live_revision`] with no backspaces.
pub fn inject_text_stream_chunk(
    text: &str,
    target: TargetIdentity,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
) -> Result<(), InjectDeliveryError> {
    inject_live_revision(0, text, target, app_stop, utterance_stop)
}

/// Revises text already typed into `target` during a still-running utterance: presses `Backspace`
/// `backspaces` times, then types `text`. Never sends `Enter`.
///
/// Rejects CR/LF in `text` before deleting anything. Waits only for OS modifier keys, not the
/// push-to-talk trigger, because the trigger is normally still held while the user speaks. Either
/// stop token cancels before the next batch. Never retries: `partial: true` means some of the
/// deletions or text may already have reached `target`.
pub fn inject_live_revision(
    backspaces: usize,
    text: &str,
    target: TargetIdentity,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
) -> Result<(), InjectDeliveryError> {
    inject_live_revision_with(
        backspaces,
        text,
        target,
        StopSignals {
            app: app_stop,
            utterance: Some(utterance_stop),
        },
        CHUNK_PACING_DELAY,
        MODIFIER_POLL_INTERVAL,
        any_modifier_held,
        TargetIdentity::capture,
        send_inputs,
    )
}

/// Sends the closing `Enter` for text already streamed into `target`.
///
/// Waits until OS modifiers and `trigger_held` are all released, so a second utterance being
/// recorded does not submit the first one early. Never retries: `partial: true` means the
/// `Enter` press was queued and may have submitted.
pub fn inject_enter_guarded(
    target: TargetIdentity,
    app_stop: &StopToken,
    utterance_stop: &StopToken,
    trigger_held: &AtomicBool,
) -> Result<(), InjectDeliveryError> {
    inject_enter_guarded_with(
        target,
        StopSignals {
            app: app_stop,
            utterance: Some(utterance_stop),
        },
        CHUNK_PACING_DELAY,
        MODIFIER_POLL_INTERVAL,
        trigger_held,
        any_modifier_held,
        TargetIdentity::capture,
        send_inputs,
    )
}

fn hwnd_from(raw: NonZeroIsize) -> HWND {
    HWND(raw.get() as *mut std::ffi::c_void)
}

/// Returns the current foreground top-level window handle, if any.
#[must_use]
pub fn foreground_top_hwnd() -> Option<NonZeroIsize> {
    // SAFETY: `GetForegroundWindow` has no preconditions and returns a handle or null.
    let top = unsafe { GetForegroundWindow() };
    NonZeroIsize::new(top.0 as isize)
}

/// Returns the window title for display, cut to a 128-unit UTF-16 buffer (including the NUL), or
/// `"(untitled)"` if it is empty or unavailable.
#[must_use]
pub fn target_window_title(top_hwnd: NonZeroIsize) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a valid writable slice whose length the binding passes to Windows; a stale
    // handle only makes the call return 0.
    let len = unsafe { GetWindowTextW(hwnd_from(top_hwnd), &mut buf) };
    if len <= 0 {
        return "(untitled)".to_string();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Returns the PID owning `hwnd`, or `None` if the window no longer exists.
fn window_pid(hwnd: HWND) -> Option<NonZeroU32> {
    // SAFETY: `IsWindow` accepts any handle value, including stale ones.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer; a handle that went stale makes the call return 0.
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if tid == 0 {
        return None;
    }
    NonZeroU32::new(pid)
}

#[allow(clippy::too_many_arguments)]
fn focus_target_window_with(
    target: TargetIdentity,
    stop: &StopToken,
    timeout: Duration,
    poll_interval: Duration,
    mut window_pid: impl FnMut() -> Option<NonZeroU32>,
    mut capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    is_iconic: impl FnOnce() -> bool,
    restore: impl FnOnce(),
    set_foreground: impl FnOnce() -> bool,
) -> Result<(), InjectError> {
    // One readiness probe, used before the switch and on every poll after it.
    let mut is_focused = || {
        if is_shutdown_requested(stop) {
            return Err(InjectError::Cancelled);
        }
        if window_pid() != Some(target.pid) {
            return Err(InjectError::Failed(
                "Target window is no longer open".to_string(),
            ));
        }
        Ok(capture_target() == Ok(target))
    };

    if is_focused()? {
        return Ok(());
    }
    if is_iconic() {
        restore();
    }
    if !set_foreground() {
        return if is_focused()? {
            Ok(())
        } else {
            Err(InjectError::Failed(
                "Windows denied focus switch to target window".to_string(),
            ))
        };
    }

    let started = Instant::now();
    while !is_focused()? {
        if started.elapsed() >= timeout {
            return Err(InjectError::Failed(
                "Could not restore focus to the original target input".to_string(),
            ));
        }
        thread::sleep(poll_interval);
    }
    Ok(())
}

/// Brings `target` back to the foreground, restoring it if minimized, and waits up to `timeout`
/// until its original input control has focus again.
///
/// Fails if the window closed, Windows refuses the switch, or a different control in the window
/// has focus, so text is never sent to an input the user did not dictate into.
pub fn focus_target_window(
    target: TargetIdentity,
    stop: &StopToken,
    timeout: Duration,
) -> Result<(), InjectError> {
    let hwnd = hwnd_from(target.top_hwnd);
    focus_target_window_with(
        target,
        stop,
        timeout,
        FOCUS_POLL_INTERVAL,
        || window_pid(hwnd),
        TargetIdentity::capture,
        || {
            // SAFETY: `IsIconic` only queries window state. `window_pid(hwnd)` verified the
            // handle and owning PID immediately before, and `is_focused` re-verifies exact target
            // identity after switching (narrow Win32 HWND-reuse race cannot bypass post-check).
            unsafe { IsIconic(hwnd) }.as_bool()
        },
        || {
            // SAFETY: `ShowWindowAsync` posts a show request without blocking on a hung target.
            // `window_pid(hwnd)` verified handle and PID beforehand, and post-switch polling
            // requires exact `TargetIdentity` (`top_hwnd`, `pid`, `focus_hwnd`) before returning.
            let _ = unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
        },
        || {
            // SAFETY: `SetForegroundWindow` takes a plain HWND checked by `window_pid(hwnd)`
            // beforehand; foreground lock returns `false`, and post-switch polling verifies exact
            // `TargetIdentity` (`top_hwnd`, `pid`, `focus_hwnd`) before injection proceeds.
            unsafe { SetForegroundWindow(hwnd) }.as_bool()
        },
    )
}

/// Single process-wide atomic flag required because Win32 `PHANDLER_ROUTINE` carries no user
/// context pointer (C-RT 5 exception documented in `docs/dictate-plan.md` 2.5).
static CTRL_C_REQUESTED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    if ctrl_type == CTRL_C_EVENT || ctrl_type == CTRL_BREAK_EVENT {
        CTRL_C_REQUESTED.store(true, Ordering::Release);
        return BOOL(1);
    }
    BOOL(0)
}

/// Returns `true` if a console `Ctrl+C` / `Ctrl+Break` event has been observed.
#[must_use]
pub fn ctrl_c_requested() -> bool {
    CTRL_C_REQUESTED.load(Ordering::Acquire)
}

/// Returns `true` if either `stop` was signalled or the console `Ctrl+C` handler fired.
///
/// Checked immediately before every `SendInput` call so cancellation is never delayed by the
/// main event loop's polling interval.
#[must_use]
pub fn is_shutdown_requested(stop: &StopToken) -> bool {
    stop.is_stopped() || ctrl_c_requested()
}

/// RAII guard for the process console `Ctrl+C` / `Ctrl+Break` handler; unregisters on drop.
pub struct ConsoleCtrlGuard {
    _private: (),
}

impl ConsoleCtrlGuard {
    /// Installs the Win32 console control handler once at CLI startup.
    pub fn install() -> Result<Self, String> {
        CTRL_C_REQUESTED.store(false, Ordering::Release);
        // SAFETY: `console_ctrl_handler` matches `PHANDLER_ROUTINE` and only writes an atomic bool.
        unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), true) }
            .map_err(|err| format!("Could not install console Ctrl+C handler: {err}"))?;
        Ok(Self { _private: () })
    }
}

impl Drop for ConsoleCtrlGuard {
    fn drop(&mut self) {
        // SAFETY: Removes the exact handler installed by `ConsoleCtrlGuard::install`.
        let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), false) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_target() -> TargetIdentity {
        TargetIdentity {
            top_hwnd: NonZeroIsize::new(1).unwrap(),
            pid: NonZeroU32::new(1).unwrap(),
            focus_hwnd: NonZeroIsize::new(2).unwrap(),
        }
    }

    /// Same window and process as `target`, but a different focused input control.
    fn other_input_in(target: TargetIdentity) -> TargetIdentity {
        TargetIdentity {
            focus_hwnd: NonZeroIsize::new(77).unwrap(),
            ..target
        }
    }

    fn app_only(stop: &StopToken) -> StopSignals<'_> {
        StopSignals {
            app: stop,
            utterance: None,
        }
    }

    #[test]
    fn build_unicode_batches_handles_hangul_surrogate_pairs_and_6000_chars() {
        let mixed = "한글 test 🚀!";
        let batches = build_unicode_batches(mixed, 32);
        assert_eq!(batches.len(), 1);
        let events: Vec<(u16, KEYBD_EVENT_FLAGS)> = batches[0]
            .iter()
            .map(|inp| unsafe { (inp.Anonymous.ki.wScan, inp.Anonymous.ki.dwFlags) })
            .collect();
        // Rocket emoji U+1F680 encodes as surrogate pair [0xD83D, 0xDE80]:
        // must emit [hi_down, lo_down, hi_up, lo_up] atomically.
        let rocket_pos = events
            .iter()
            .position(|&(scan, _)| scan == 0xD83D)
            .expect("high surrogate present");
        assert_eq!(
            &events[rocket_pos..rocket_pos + 4],
            &[
                (0xD83D, KEYEVENTF_UNICODE),
                (0xDE80, KEYEVENTF_UNICODE),
                (0xD83D, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                (0xDE80, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]
        );

        let long_text = format!("{}END_6000!!", "가나다라abcd12".repeat(599));
        assert_eq!(long_text.encode_utf16().count(), 6000);
        let long_batches = build_unicode_batches(&long_text, DEFAULT_UNICODE_CHUNK_CHARS);
        let total_events: usize = long_batches.iter().map(Vec::len).sum();
        assert_eq!(total_events, 12_000);
        assert!(long_batches
            .iter()
            .all(|b| b.len() <= DEFAULT_UNICODE_CHUNK_CHARS * 2));

        // 31 BMP chars + 1 emoji (2 UTF-16 units) must push emoji into batch 2 so batch 1 stays <= 32 units.
        let boundary = format!("{}🚀", "a".repeat(31));
        let boundary_batches = build_unicode_batches(&boundary, 32);
        assert_eq!(boundary_batches.len(), 2);
        assert_eq!(boundary_batches[0].len(), 62);
        assert_eq!(boundary_batches[1].len(), 4);
    }

    #[test]
    fn build_enter_inputs_presses_and_releases_vk_return() {
        let enter = build_enter_inputs();
        let pairs: Vec<(VIRTUAL_KEY, KEYBD_EVENT_FLAGS)> = enter
            .iter()
            .map(|inp| unsafe { (inp.Anonymous.ki.wVk, inp.Anonymous.ki.dwFlags) })
            .collect();
        assert_eq!(
            pairs,
            vec![
                (VK_RETURN, KEYBD_EVENT_FLAGS(0)),
                (VK_RETURN, KEYEVENTF_KEYUP),
            ]
        );
    }

    fn vk_events(batch: &[INPUT]) -> Vec<(VIRTUAL_KEY, KEYBD_EVENT_FLAGS)> {
        batch
            .iter()
            .map(|inp| unsafe { (inp.Anonymous.ki.wVk, inp.Anonymous.ki.dwFlags) })
            .collect()
    }

    #[test]
    fn build_backspace_batches_splits_down_up_pairs_at_chunk_limit() {
        let press = [(VK_BACK, KEYBD_EVENT_FLAGS(0)), (VK_BACK, KEYEVENTF_KEYUP)];
        // (count, chunk, expected presses per batch)
        let cases: [(usize, usize, &[usize]); 6] = [
            (0, 32, &[]),
            (1, 32, &[1]),
            (32, 32, &[32]),
            (33, 32, &[32, 1]),
            (40, 32, &[32, 8]),
            (2, 0, &[1, 1]),
        ];
        for (count, chunk, presses) in cases {
            let batches = build_backspace_batches(count, chunk);
            let actual: Vec<_> = batches.iter().map(|b| vk_events(b)).collect();
            let expected: Vec<_> = presses.iter().map(|&n| press.repeat(n)).collect();
            assert_eq!(actual, expected, "count {count} chunk {chunk}");
        }
    }

    /// Runs `inject_live_revision_with` with no modifier held. `capture` and `send` receive the
    /// number of batches sent so far. Returns the result and the batches passed to `send`.
    fn revise(
        backspaces: usize,
        text: &str,
        stops: StopSignals<'_>,
        capture: impl Fn(usize) -> TargetIdentity,
        mut send: impl FnMut(usize, &[INPUT]) -> u32,
    ) -> (Result<(), InjectDeliveryError>, Vec<Vec<INPUT>>) {
        let sent = std::cell::RefCell::new(Vec::new());
        let res = inject_live_revision_with(
            backspaces,
            text,
            dummy_target(),
            stops,
            Duration::ZERO,
            Duration::ZERO,
            || false,
            || Ok(capture(sent.borrow().len())),
            |batch| {
                let accepted = send(sent.borrow().len(), batch);
                sent.borrow_mut().push(batch.to_vec());
                accepted
            },
        );
        (res, sent.into_inner())
    }

    fn accept_all(_: usize, batch: &[INPUT]) -> u32 {
        batch.len() as u32
    }

    #[test]
    fn live_revision_sends_backspaces_then_text() {
        let stop = StopToken::new();
        let (res, sent) = revise(40, "가나", app_only(&stop), |_| dummy_target(), accept_all);
        assert_eq!(res, Ok(()));
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [64, 16, 4]);
        assert!(sent[..2]
            .iter()
            .all(|b| vk_events(b).iter().all(|&(vk, _)| vk == VK_BACK)));
        let scans: Vec<u16> = sent[2]
            .iter()
            .map(|inp| unsafe { inp.Anonymous.ki.wScan })
            .collect();
        assert_eq!(scans, [0xAC00, 0xAC00, 0xB098, 0xB098]);
    }

    #[test]
    fn live_revision_rejects_line_breaks_before_deleting_and_skips_empty() {
        let stop = StopToken::new();
        for backspaces in [0, 5] {
            for text in ["a\nb", "a\r\nb", "a\r"] {
                let (res, sent) = revise(
                    backspaces,
                    text,
                    app_only(&stop),
                    |_| dummy_target(),
                    accept_all,
                );
                assert!(
                    matches!(res, Err(InjectDeliveryError::Failed { partial: false, .. })),
                    "{text:?}: {res:?}"
                );
                assert!(sent.is_empty());
            }
        }
        let (res, sent) = revise(0, "", app_only(&stop), |_| dummy_target(), accept_all);
        assert_eq!(res, Ok(()));
        assert!(sent.is_empty());
    }

    #[test]
    fn live_revision_failure_or_interruption_reports_partial_and_never_retries() {
        let app = StopToken::new();
        let target = dummy_target();
        // 40 backspaces + short text = batches 0 and 1 (Backspace), 2 (text).
        // (failing batch, events accepted by it, expected partial)
        for (fail_at, accepted, expect_partial) in [
            (0, 0, false),
            (0, 1, true),
            (1, 0, true),
            (2, 0, true),
            (2, 1, true),
        ] {
            let (res, sent) = revise(
                40,
                "가나",
                app_only(&app),
                |_| target,
                |idx, batch| {
                    if idx == fail_at {
                        accepted
                    } else {
                        batch.len() as u32
                    }
                },
            );
            assert!(
                matches!(res, Err(InjectDeliveryError::Failed { partial, .. }) if partial == expect_partial),
                "batch {fail_at} accepted {accepted}: {res:?}"
            );
            assert_eq!(sent.len(), fail_at + 1);
        }

        // Focus change or utterance stop once `done` batches were sent.
        for done in 0..3 {
            let moved = |sent: usize| {
                if sent == done {
                    other_input_in(target)
                } else {
                    target
                }
            };
            let (res, sent) = revise(40, "가나", app_only(&app), moved, accept_all);
            assert!(
                matches!(res, Err(InjectDeliveryError::Failed { partial, .. }) if partial == (done > 0)),
                "focus change after {done}: {res:?}"
            );
            assert_eq!(sent.len(), done);

            let utterance = StopToken::new();
            if done == 0 {
                utterance.stop();
            }
            let stops = StopSignals {
                app: &app,
                utterance: Some(&utterance),
            };
            let (res, sent) = revise(
                40,
                "가나",
                stops,
                |_| target,
                |idx, batch| {
                    if idx + 1 == done {
                        utterance.stop();
                    }
                    batch.len() as u32
                },
            );
            let partial = done > 0;
            assert_eq!(res, Err(InjectDeliveryError::Cancelled { partial }));
            assert_eq!(sent.len(), done);
        }
    }

    #[test]
    fn inject_text_rejects_newlines_regardless_of_submit_and_skips_empty() {
        let stop = StopToken::new();
        let target = dummy_target();
        assert_eq!(
            inject_text("", target, InjectOptions { submit: false }, &stop),
            Ok(())
        );
        for submit in [false, true] {
            for sample in ["line1\nline2", "line1\r\nline2", "line1\r"] {
                let err = inject_text(sample, target, InjectOptions { submit }, &stop).unwrap_err();
                assert!(matches!(err, InjectError::Failed(_)), "{sample:?}: {err:?}");
            }
        }
    }

    #[test]
    fn inject_text_cancels_immediately_when_stop_is_signalled() {
        let stop = StopToken::new();
        stop.stop();
        let err = inject_text(
            "hello",
            dummy_target(),
            InjectOptions { submit: true },
            &stop,
        )
        .unwrap_err();
        assert_eq!(err, InjectError::Cancelled);
    }

    #[test]
    fn s2_inject_waits_over_500ms_for_modifiers_then_delivers_with_enter() {
        let stop = StopToken::new();
        let target = dummy_target();
        let started = std::time::Instant::now();
        let mut batches_sent = 0usize;
        let res = inject_text_with(
            "hello",
            target,
            InjectOptions { submit: true },
            app_only(&stop),
            Duration::ZERO,
            Duration::from_millis(10),
            None,
            || started.elapsed() < Duration::from_millis(520),
            || Ok(target),
            |batch| {
                batches_sent += 1;
                batch.len() as u32
            },
        );
        assert_eq!(res, Ok(()));
        assert!(started.elapsed() >= Duration::from_millis(520));
        assert_eq!(batches_sent, 2); // 1 text batch + 1 Enter batch
    }

    #[test]
    fn s2_inject_aborts_if_target_changes_after_modifier_release() {
        let stop = StopToken::new();
        let target = dummy_target();
        let other = TargetIdentity {
            top_hwnd: NonZeroIsize::new(9).unwrap(),
            pid: NonZeroU32::new(9).unwrap(),
            focus_hwnd: NonZeroIsize::new(10).unwrap(),
        };
        let held_polls = std::cell::Cell::new(2usize);
        let released = std::cell::Cell::new(false);
        let mut send_calls = 0usize;
        let err = inject_text_with(
            "hello",
            target,
            InjectOptions { submit: true },
            app_only(&stop),
            Duration::ZERO,
            Duration::ZERO,
            None,
            || {
                let n = held_polls.get();
                if n > 0 {
                    held_polls.set(n - 1);
                    true
                } else {
                    released.set(true);
                    false
                }
            },
            || {
                if released.get() {
                    Ok(other)
                } else {
                    Ok(target)
                }
            },
            |batch| {
                send_calls += 1;
                batch.len() as u32
            },
        )
        .unwrap_err();
        assert!(matches!(
            err,
            InjectDeliveryError::Failed { partial: false, .. }
        ));
        assert_eq!(send_calls, 0);
    }

    /// Sends two text batches plus Enter, with `send_fn(call_number, batch)` as fake `SendInput`.
    /// Returns the result and how many times `SendInput` would have been called.
    fn send_two_batches(
        stops: StopSignals<'_>,
        mut send_fn: impl FnMut(usize, &[INPUT]) -> u32,
    ) -> (Result<(), InjectDeliveryError>, usize) {
        let target = dummy_target();
        let mut calls = 0;
        let res = inject_text_with(
            &"a".repeat(40),
            target,
            InjectOptions { submit: true },
            stops,
            Duration::ZERO,
            Duration::ZERO,
            None,
            || false,
            || Ok(target),
            |batch| {
                calls += 1;
                send_fn(calls, batch)
            },
        );
        (res, calls)
    }

    #[test]
    fn s2_partial_send_failure_aborts_without_retry_or_enter() {
        let stop = StopToken::new();
        // (failing call, events accepted by it, expected partial)
        for (fail_at, sent, expect_partial) in
            [(1, 0, false), (1, 1, true), (2, 0, true), (2, 1, true)]
        {
            let (res, calls) = send_two_batches(app_only(&stop), |call, batch| {
                if call == fail_at {
                    sent
                } else {
                    batch.len() as u32
                }
            });
            assert!(
                matches!(res, Err(InjectDeliveryError::Failed { partial, .. }) if partial == expect_partial),
                "call {fail_at} sent {sent}: {res:?}"
            );
            assert_eq!(calls, fail_at); // no retry, Enter never sent
        }
    }

    #[test]
    fn utterance_stop_reports_whether_text_was_already_sent() {
        let app = StopToken::new();
        let utterance = StopToken::new();
        let stops = StopSignals {
            app: &app,
            utterance: Some(&utterance),
        };
        let (res, calls) = send_two_batches(stops, |_, batch| {
            utterance.stop();
            batch.len() as u32
        });
        assert_eq!(res, Err(InjectDeliveryError::Cancelled { partial: true }));
        assert_eq!(calls, 1);

        // Already stopped: nothing is sent.
        let (res, calls) = send_two_batches(stops, |_, batch| batch.len() as u32);
        assert_eq!(res, Err(InjectDeliveryError::Cancelled { partial: false }));
        assert_eq!(calls, 0);
    }

    #[test]
    fn public_delivery_functions_honor_their_stop_tokens() {
        // The stop check runs before any send, and `dummy_target` never matches a real window.
        let running = StopToken::new();
        let stopped = StopToken::new();
        stopped.stop();
        let target = dummy_target();
        let held = AtomicBool::new(false);
        let cancelled = Err(InjectDeliveryError::Cancelled { partial: false });
        for (app, utterance) in [(&running, &stopped), (&stopped, &running)] {
            assert_eq!(
                inject_text_stream_chunk("hi", target, app, utterance),
                cancelled
            );
            assert_eq!(
                inject_live_revision(2, "hi", target, app, utterance),
                cancelled
            );
            assert_eq!(
                inject_enter_guarded(target, app, utterance, &held),
                cancelled
            );
        }
        let opts = InjectOptions { submit: true };
        assert_eq!(
            inject_text_guarded_detailed("hi", target, opts, &stopped, &held),
            cancelled
        );
    }

    #[test]
    fn enter_waits_for_modifiers_and_trigger_and_never_retries() {
        let app = StopToken::new();
        let target = dummy_target();
        for (sent, expect_partial) in [(2, None), (1, Some(true)), (0, Some(false))] {
            let trigger_held = AtomicBool::new(true);
            let modifier_polls = std::cell::Cell::new(3usize);
            let mut captures = 0usize;
            let mut send_calls = 0usize;
            let res = inject_enter_guarded_with(
                target,
                app_only(&app),
                Duration::ZERO,
                Duration::ZERO,
                &trigger_held,
                || {
                    let left = modifier_polls.get();
                    modifier_polls.set(left.saturating_sub(1));
                    left > 0
                },
                || {
                    // The trigger outlasts the modifiers, so both have to be waited for.
                    captures += 1;
                    if captures == 6 {
                        trigger_held.store(false, Ordering::Release);
                    }
                    Ok(target)
                },
                |batch| {
                    assert_eq!(modifier_polls.get(), 0);
                    assert!(!trigger_held.load(Ordering::Acquire));
                    assert_eq!(batch.len(), 2);
                    send_calls += 1;
                    sent
                },
            );
            let partial = match res {
                Ok(()) => None,
                Err(InjectDeliveryError::Failed { partial, .. }) => Some(partial),
                Err(err) => panic!("unexpected {err:?}"),
            };
            assert_eq!(partial, expect_partial, "sent {sent}/2");
            assert_eq!(send_calls, 1);
        }
    }

    #[test]
    fn enter_aborts_while_waiting_on_target_change_or_utterance_stop() {
        let app = StopToken::new();
        let target = dummy_target();
        for change_target in [true, false] {
            let utterance = StopToken::new();
            let trigger_held = AtomicBool::new(true);
            let mut captures = 0usize;
            let err = inject_enter_guarded_with(
                target,
                StopSignals {
                    app: &app,
                    utterance: Some(&utterance),
                },
                Duration::ZERO,
                Duration::ZERO,
                &trigger_held,
                || false,
                || {
                    captures += 1;
                    if captures < 3 {
                        return Ok(target);
                    }
                    if change_target {
                        return Ok(other_input_in(target));
                    }
                    utterance.stop();
                    Ok(target)
                },
                |_| panic!("Enter must not be sent"),
            )
            .unwrap_err();
            if change_target {
                assert!(matches!(
                    err,
                    InjectDeliveryError::Failed { partial: false, .. }
                ));
            } else {
                assert_eq!(err, InjectDeliveryError::Cancelled { partial: false });
            }
        }
    }

    /// Runs `focus_target_window_with` on a fake window. `pid` and `focused` receive the number of
    /// earlier calls to themselves. Returns the result and the window actions taken, in order.
    fn focus_fake_window(
        stop: &StopToken,
        iconic: bool,
        switch_allowed: bool,
        pid: impl Fn(usize) -> Option<NonZeroU32>,
        focused: impl Fn(usize) -> TargetIdentity,
    ) -> (Result<(), InjectError>, Vec<&'static str>) {
        let actions = std::cell::RefCell::new(Vec::new());
        let (mut pid_calls, mut capture_calls) = (0, 0);
        let res = focus_target_window_with(
            dummy_target(),
            stop,
            Duration::from_millis(10),
            Duration::from_millis(1),
            || {
                pid_calls += 1;
                pid(pid_calls - 1)
            },
            || {
                capture_calls += 1;
                Ok(focused(capture_calls - 1))
            },
            || iconic,
            || actions.borrow_mut().push("restore"),
            || {
                actions.borrow_mut().push("switch");
                switch_allowed
            },
        );
        (res, actions.into_inner())
    }

    fn failed(reason: &str) -> Result<(), InjectError> {
        Err(InjectError::Failed(reason.to_string()))
    }

    #[test]
    fn focus_rejects_closed_or_reused_window() {
        let stop = StopToken::new();
        let target = dummy_target();
        let closed = failed("Target window is no longer open");
        for pid in [None, NonZeroU32::new(99)] {
            let (res, actions) = focus_fake_window(&stop, true, true, |_| pid, |_| target);
            assert_eq!(res, closed);
            assert!(actions.is_empty());
        }
        // Closed while waiting for focus after the switch.
        let (res, _) = focus_fake_window(
            &stop,
            false,
            true,
            |call| (call < 2).then_some(target.pid),
            |_| other_input_in(target),
        );
        assert_eq!(res, closed);
    }

    #[test]
    fn focus_requires_allowed_switch_and_exact_input() {
        let stop = StopToken::new();
        let target = dummy_target();
        let other = other_input_in(target);
        let alive = |_: usize| Some(target.pid);

        // Already focused: no window action.
        let (res, actions) = focus_fake_window(&stop, true, true, alive, |_| target);
        assert_eq!((res, actions), (Ok(()), vec![]));

        let (res, actions) = focus_fake_window(&stop, false, false, alive, |_| other);
        assert_eq!(res, failed("Windows denied focus switch to target window"));
        assert_eq!(actions, ["switch"]);

        // Reported as denied, but the target has focus anyway.
        let after_first = |call: usize| if call == 0 { other } else { target };
        let (res, _) = focus_fake_window(&stop, false, false, alive, after_first);
        assert_eq!(res, Ok(()));

        // Right window, wrong input control.
        let (res, _) = focus_fake_window(&stop, false, true, alive, |_| other);
        assert_eq!(
            res,
            failed("Could not restore focus to the original target input")
        );

        // Minimized window is restored first, then focus arrives after a few polls.
        let after_polls = |call: usize| if call < 3 { other } else { target };
        let (res, actions) = focus_fake_window(&stop, true, true, alive, after_polls);
        assert_eq!(res, Ok(()));
        assert_eq!(actions, ["restore", "switch"]);
    }

    #[test]
    fn focus_cancels_before_and_during_polling() {
        let target = dummy_target();
        let stop = StopToken::new();
        let (res, actions) = focus_fake_window(
            &stop,
            false,
            true,
            |_| Some(target.pid),
            |call| {
                if call == 1 {
                    stop.stop();
                }
                other_input_in(target)
            },
        );
        assert_eq!(res, Err(InjectError::Cancelled));
        assert_eq!(actions, ["switch"]);

        let (res, actions) = focus_fake_window(&stop, true, true, |_| Some(target.pid), |_| target);
        assert_eq!(res, Err(InjectError::Cancelled));
        assert!(actions.is_empty());
    }

    #[test]
    fn rctrl_trigger_held_delays_delivery_and_enter_until_released() {
        let stop = StopToken::new();
        let target = dummy_target();
        let trigger_held = std::sync::Arc::new(AtomicBool::new(true));
        let release_flag = std::sync::Arc::clone(&trigger_held);

        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            release_flag.store(false, Ordering::Release);
        });

        let started = std::time::Instant::now();
        let mut batches_sent = 0usize;
        let res = inject_text_with(
            "first utterance",
            target,
            InjectOptions { submit: true },
            app_only(&stop),
            Duration::ZERO,
            Duration::from_millis(10),
            Some(&trigger_held),
            || false,
            || Ok(target),
            |batch| {
                assert!(
                    !trigger_held.load(Ordering::Acquire),
                    "must not inject text or Enter while rctrl trigger is held for utterance 2"
                );
                batches_sent += 1;
                batch.len() as u32
            },
        );
        releaser.join().unwrap();
        assert_eq!(res, Ok(()));
        assert!(started.elapsed() >= Duration::from_millis(70));
        assert_eq!(batches_sent, 2); // text + Enter
    }
}

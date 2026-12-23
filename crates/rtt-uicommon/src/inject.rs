//! Windows text injection via chunked `SendInput(KEYEVENTF_UNICODE)` + foreground target identity
//! verification + lock-free console `Ctrl+C` guard (Path A, `docs/dictate-plan.md` v5).

use std::num::{NonZeroIsize, NonZeroU32};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rtt_core::StopToken;
use windows::core::BOOL;
use windows::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN,
    VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

/// UTF-16 code units sent per `SendInput` batch (empirically verified in Phase 0 against
/// Windows Terminal up to 6,000 UTF-16 units without overflowing the Win32 input queue).
pub const DEFAULT_UNICODE_CHUNK_CHARS: usize = 32;

const CHUNK_PACING_DELAY: Duration = Duration::from_millis(10);
const MODIFIER_POLL_INTERVAL: Duration = Duration::from_millis(10);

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

/// Non-zero Win32 target window identity captured when recording stops.
///
/// Captures top-level foreground HWND, owning PID, and thread focus HWND (`GetGUIThreadInfo`).
/// Query failures return `Err` rather than normalizing to `0` so two failed queries never match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

fn send_inputs(inputs: &[INPUT]) -> Result<(), InjectError> {
    let expected = inputs.len() as u32;
    let size = std::mem::size_of::<INPUT>() as i32;
    // SAFETY: `inputs` is a valid contiguous slice of initialized Win32 `INPUT` structs.
    let sent = unsafe { SendInput(inputs, size) };
    if sent == expected {
        Ok(())
    } else {
        Err(InjectError::Failed(format!(
            "SendInput delivered {sent}/{expected} events (target window may be elevated)"
        )))
    }
}

fn ensure_ready_with(
    target: TargetIdentity,
    stop: &StopToken,
    capture_target: &mut impl FnMut() -> Result<TargetIdentity, String>,
) -> Result<(), InjectError> {
    if is_shutdown_requested(stop) {
        return Err(InjectError::Cancelled);
    }
    let current = capture_target().map_err(InjectError::Failed)?;
    if current != target {
        return Err(InjectError::Failed(
            "Focused window changed before text delivery".to_string(),
        ));
    }
    Ok(())
}

/// Waits without timeout until physically held modifier keys release so back-to-back PTT does
/// not drop a completed utterance, aborting immediately on shutdown or target focus change.
fn wait_for_modifiers_released_with(
    target: TargetIdentity,
    stop: &StopToken,
    poll_interval: Duration,
    is_modifier_held: &mut impl FnMut() -> bool,
    capture_target: &mut impl FnMut() -> Result<TargetIdentity, String>,
) -> Result<(), InjectError> {
    while is_modifier_held() {
        ensure_ready_with(target, stop, capture_target)?;
        if !poll_interval.is_zero() {
            thread::sleep(poll_interval);
        }
    }
    ensure_ready_with(target, stop, capture_target)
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
    stop: &StopToken,
    pacing: Duration,
    mod_poll: Duration,
    trigger_held: Option<&AtomicBool>,
    mut is_modifier_held: impl FnMut() -> bool,
    mut capture_target: impl FnMut() -> Result<TargetIdentity, String>,
    mut send_fn: impl FnMut(&[INPUT]) -> Result<(), InjectError>,
) -> Result<(), InjectError> {
    if text.is_empty() {
        return Ok(());
    }
    if text.contains('\r') || text.contains('\n') {
        return Err(InjectError::Failed(
            "Transcribed text contains line breaks; skipped injection".to_string(),
        ));
    }

    let batches = build_unicode_batches(text, DEFAULT_UNICODE_CHUNK_CHARS);
    let mut is_held = || is_input_held(&mut is_modifier_held, trigger_held);

    for (idx, batch) in batches.iter().enumerate() {
        if idx > 0 && !pacing.is_zero() {
            thread::sleep(pacing);
        }
        wait_for_modifiers_released_with(
            target,
            stop,
            mod_poll,
            &mut is_held,
            &mut capture_target,
        )?;
        send_fn(batch)?;
    }

    if opts.submit {
        if !pacing.is_zero() {
            thread::sleep(pacing);
        }
        wait_for_modifiers_released_with(
            target,
            stop,
            mod_poll,
            &mut is_held,
            &mut capture_target,
        )?;
        let enter = build_enter_inputs();
        send_fn(&enter)?;
    }

    Ok(())
}

fn inject_text_live(
    text: &str,
    target: TargetIdentity,
    opts: InjectOptions,
    stop: &StopToken,
    trigger_held: Option<&AtomicBool>,
) -> Result<(), InjectError> {
    inject_text_with(
        text,
        target,
        opts,
        stop,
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
    inject_text_live(text, target, opts, stop, None)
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
    inject_text_live(text, target, opts, stop, Some(trigger_held))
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
            &stop,
            Duration::ZERO,
            Duration::from_millis(10),
            None,
            || started.elapsed() < Duration::from_millis(520),
            || Ok(target),
            |_| {
                batches_sent += 1;
                Ok(())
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
            &stop,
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
            |_| {
                send_calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(err, InjectError::Failed(_)));
        assert_eq!(send_calls, 0);
    }

    #[test]
    fn s2_partial_send_failure_aborts_without_retry_or_enter() {
        let stop = StopToken::new();
        let target = dummy_target();
        let two_chunks = "a".repeat(40);
        let mut send_calls = 0usize;
        let err = inject_text_with(
            &two_chunks,
            target,
            InjectOptions { submit: true },
            &stop,
            Duration::ZERO,
            Duration::ZERO,
            None,
            || false,
            || Ok(target),
            |_| {
                send_calls += 1;
                if send_calls == 2 {
                    Err(InjectError::Failed("partial SendInput".to_string()))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, InjectError::Failed(_)));
        assert_eq!(send_calls, 2); // chunk 1 ok, chunk 2 failed, Enter never sent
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
            &stop,
            Duration::ZERO,
            Duration::from_millis(10),
            Some(&trigger_held),
            || false,
            || Ok(target),
            |_| {
                assert!(
                    !trigger_held.load(Ordering::Acquire),
                    "must not inject text or Enter while rctrl trigger is held for utterance 2"
                );
                batches_sent += 1;
                Ok(())
            },
        );
        releaser.join().unwrap();
        assert_eq!(res, Ok(()));
        assert!(started.elapsed() >= Duration::from_millis(70));
        assert_eq!(batches_sent, 2); // text + Enter
    }
}

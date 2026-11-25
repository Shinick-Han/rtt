//! Windows global hotkey listener running on a dedicated Win32 message thread (T3.6).

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use rtt_core::StopToken;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT,
};

const HOTKEY_ID: i32 = 1;

/// Parsed Windows global hotkey chord (`RegisterHotKey` modifiers and virtual-key code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    /// Win32 modifier mask (`MOD_CONTROL`, `MOD_ALT`, `MOD_SHIFT`, `MOD_WIN`, `MOD_NOREPEAT`).
    pub modifiers: u32,
    /// Win32 virtual-key code (`VK_*` or ASCII `'A'..='Z'` / `'0'..='9'`).
    pub vk: u32,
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
            "space" => vk = Some(0x20),
            "enter" | "return" => vk = Some(0x0D),
            "tab" => vk = Some(0x09),
            "esc" | "escape" => vk = Some(0x1B),
            token if token.len() == 1 => {
                let ch = token.as_bytes()[0];
                if ch.is_ascii_alphanumeric() {
                    vk = Some(u32::from(ch.to_ascii_uppercase()));
                } else {
                    return None;
                }
            }
            token if token.starts_with('f') && token.len() >= 2 => {
                let num: u32 = token[1..].parse().ok()?;
                if (1..=24).contains(&num) {
                    vk = Some(0x70 + num - 1);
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

/// Handle owning the dedicated global hotkey thread.
///
/// Stopping posts `WM_QUIT` to the thread's Win32 message queue so it exits well within 500ms.
pub struct HotkeyHandle {
    thread_id: Option<u32>,
    stop: StopToken,
    join: Option<JoinHandle<()>>,
}

impl HotkeyHandle {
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
            return Self {
                thread_id: None,
                stop,
                join: None,
            };
        };

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Option<u32>>(1);
        let thread_stop = stop.clone();

        let builder = thread::Builder::new().name("rtt-hotkey".to_string());
        let spawn_result = builder.spawn(move || {
            let mut msg = MSG::default();
            // SAFETY: `PeekMessageW` with `HWND(None)` forces creation of this thread's Win32
            // message queue before we publish `thread_id` for `PostThreadMessageW(WM_QUIT)`.
            let thread_id = unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                GetCurrentThreadId()
            };

            // SAFETY: `RegisterHotKey` registers a thread-owned hotkey (`HWND::default()`) with
            // valid modifier flags and virtual key code parsed above.
            let registered = unsafe {
                RegisterHotKey(
                    Some(HWND::default()),
                    HOTKEY_ID,
                    HOT_KEY_MODIFIERS(parsed.modifiers),
                    parsed.vk,
                )
            };

            if let Err(err) = registered {
                log::warn!("RegisterHotKey failed for {hotkey_spec:?}: {err}");
                let _ = ready_tx.send(None);
                on_failed();
                return;
            }

            let _ = ready_tx.send(Some(thread_id));

            while !thread_stop.is_stopped() {
                // SAFETY: `GetMessageW` blocks on this thread's own message queue and writes into
                // our stack-allocated `MSG`. Returns 0 on `WM_QUIT` and -1 on error.
                let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                if ret.0 <= 0 {
                    break;
                }
                if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                    on_trigger();
                }
            }

            // SAFETY: Unregisters the same thread-owned hotkey ID registered above.
            unsafe {
                let _ = UnregisterHotKey(Some(HWND::default()), HOTKEY_ID);
            }
        });

        match spawn_result {
            Ok(join) => {
                let thread_id = ready_rx.recv().ok().flatten();
                Self {
                    thread_id,
                    stop,
                    join: Some(join),
                }
            }
            Err(err) => {
                log::warn!("failed to spawn hotkey thread: {err}");
                Self {
                    thread_id: None,
                    stop,
                    join: None,
                }
            }
        }
    }

    /// Returns `true` if the hotkey was successfully registered on Windows.
    #[must_use]
    pub fn is_registered(&self) -> bool {
        self.thread_id.is_some()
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
    }

    #[test]
    fn rejects_invalid_hotkey_specs() {
        assert_eq!(parse_hotkey(""), None);
        assert_eq!(parse_hotkey("ctrl+alt"), None);
        assert_eq!(parse_hotkey("ctrl+boguskey"), None);
        assert_eq!(parse_hotkey("ctrl+f25"), None);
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

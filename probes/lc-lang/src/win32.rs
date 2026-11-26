//! Live Windows backend for P-L1 (`probes/lc-lang`) using `rtt-captions` and Win32 Console
//! Ctrl+C/close emergency registry restoration.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rtt_captions::{
    find_live_captions_window, CaptionRegistry, LiveCaptionsController, UiaCaptionReader,
    Win32CaptionRegistry,
};
use rtt_core::StopToken;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Console::{
    SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
    CTRL_SHUTDOWN_EVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_CLOSE,
};

use crate::probe::{sanitize_guidance_for_log, LaunchObservation, ProbeBackend, WindowSample};

const POLL_SLICE: Duration = Duration::from_millis(50);
const SAMPLE_SLICE: Duration = Duration::from_millis(25);

struct EmergencyState {
    stop: StopToken,
    original_registry: Option<String>,
    launched_hwnd: Option<isize>,
    backup_path: Option<std::path::PathBuf>,
    restored: bool,
}

static EMERGENCY: OnceLock<Mutex<Option<EmergencyState>>> = OnceLock::new();

fn emergency_slot() -> &'static Mutex<Option<EmergencyState>> {
    EMERGENCY.get_or_init(|| Mutex::new(None))
}

/// Registers a Win32 console control handler so Ctrl+C, Ctrl+Break, console close, logoff,
/// or shutdown signals stop the probe and immediately restore the original `CaptionLanguage`.
pub fn install_ctrl_handler(
    stop: StopToken,
    original_registry: Option<String>,
    backup_path: Option<std::path::PathBuf>,
) -> Result<(), String> {
    if let Ok(mut guard) = emergency_slot().lock() {
        *guard = Some(EmergencyState {
            stop,
            original_registry,
            launched_hwnd: None,
            backup_path,
            restored: false,
        });
    }
    // SAFETY: `console_ctrl_handler` has the exact `PHANDLER_ROUTINE` signature and uses only
    // thread-safe Win32 calls and mutex-guarded state.
    unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), true) }
        .map_err(|e| format!("SetConsoleCtrlHandler failed: {e}"))
}

/// Clears emergency handler state after normal cleanup finishes.
pub fn clear_ctrl_handler_state() {
    if let Ok(mut guard) = emergency_slot().lock() {
        if let Some(state) = guard.as_mut() {
            state.restored = true;
            state.launched_hwnd = None;
        }
    }
}

fn set_emergency_hwnd(hwnd: Option<HWND>) {
    if let Ok(mut guard) = emergency_slot().lock() {
        if let Some(state) = guard.as_mut() {
            state.launched_hwnd = hwnd.map(|h| h.0 as isize);
        }
    }
}

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    let urgent = matches!(
        ctrl_type,
        CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT
    );
    let handled = matches!(
        ctrl_type,
        CTRL_C_EVENT
            | CTRL_BREAK_EVENT
            | CTRL_CLOSE_EVENT
            | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT
    );
    if !handled {
        return BOOL(0);
    }

    if let Ok(mut guard) = emergency_slot().lock() {
        if let Some(state) = guard.as_mut() {
            let already_stopped = state.stop.is_stopped();
            state.stop.stop();
            // On console close/logoff/shutdown or a second Ctrl+C, synchronously close any
            // probe-launched Live Captions and restore the original registry value right away.
            if (urgent || already_stopped) && !state.restored {
                if let Some(raw_hwnd) = state.launched_hwnd.take() {
                    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
                    if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)).as_bool() } {
                        unsafe {
                            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        let deadline = Instant::now() + Duration::from_secs(2);
                        while Instant::now() < deadline && unsafe { IsWindow(Some(hwnd)).as_bool() }
                        {
                            thread::sleep(Duration::from_millis(30));
                        }
                    }
                }
                let reg = Win32CaptionRegistry;
                let ok = match state.original_registry.as_deref() {
                    Some(val) => reg.write_caption_language(val).is_ok(),
                    None => reg.delete_caption_language().is_ok(),
                };
                if ok {
                    state.restored = true;
                    if let Some(ref bp) = state.backup_path {
                        let _ = std::fs::remove_file(bp);
                    }
                }
            }
        }
    }

    BOOL(1)
}

/// Real Windows Live Captions + Registry backend for P-L1.
pub struct Win32ProbeBackend {
    registry: Win32CaptionRegistry,
    reader: UiaCaptionReader,
    controller: Option<LiveCaptionsController>,
}

impl Win32ProbeBackend {
    /// Initializes COM/UIA reader and registry handle without launching Live Captions.
    pub fn new() -> Result<Self, String> {
        let reader = UiaCaptionReader::new().map_err(|e| format!("UiaCaptionReader::new: {e}"))?;
        Ok(Self {
            registry: Win32CaptionRegistry,
            reader,
            controller: None,
        })
    }

    fn read_guidance_from_hwnd(&mut self, hwnd: HWND) -> Result<Option<String>, String> {
        match self.reader.read_ready_guidance(hwnd) {
            Ok(Some(text)) => {
                if let Some(clean) = sanitize_guidance_for_log(Some(text), true) {
                    return Ok(Some(clean));
                }
            }
            Ok(None) => {}
            Err(err) => {
                return Err(format!("read_ready_guidance failed: {err}"));
            }
        }

        // Fallback: check CaptionsTextBlock ONLY if it matches known idle guidance phrases.
        if let Ok(text) = self.reader.read_text(hwnd) {
            return Ok(sanitize_guidance_for_log(Some(text), false));
        }
        Ok(None)
    }
}

impl Drop for Win32ProbeBackend {
    fn drop(&mut self) {
        let _ = self.close_launched();
    }
}

impl ProbeBackend for Win32ProbeBackend {
    fn read_registry(&self) -> Result<Option<String>, String> {
        self.registry.read_caption_language()
    }

    fn write_registry(&self, tag: &str) -> Result<(), String> {
        self.registry.write_caption_language(tag)
    }

    fn delete_registry(&self) -> Result<(), String> {
        self.registry.delete_caption_language()
    }

    fn is_live_captions_running(&self) -> bool {
        find_live_captions_window().is_some()
    }

    fn launch_and_wait_guidance(
        &mut self,
        phase: &str,
        timeout: Duration,
        stop: &StopToken,
    ) -> Result<LaunchObservation, String> {
        let start = Instant::now();
        self.close_launched()?;

        let mut controller = LiveCaptionsController::attach_or_launch(timeout, stop)
            .map_err(|e| format!("attach_or_launch failed: {e}"))?;
        if !controller.launched_by_us() {
            return Err("attached to pre-existing Live Captions instead of launching".to_string());
        }
        set_emergency_hwnd(Some(controller.hwnd()));

        // Apply RTT's existing hidden state immediately upon window creation, then wait for
        // Live Captions' startup guidance banner while sampling window coordinates.
        let _ = controller.fix_and_hide();
        let mut window_samples = Vec::new();
        if let Some(s) = sample_hwnd(controller.hwnd(), &format!("{phase}_after_hide")) {
            window_samples.push(s);
        }

        let remaining = timeout.saturating_sub(start.elapsed());
        let (_resolved_hwnd, _initial_text) = self
            .reader
            .wait_for_first_read(controller.hwnd(), remaining, stop)
            .map_err(|e| format!("wait_for_first_read failed: {e}"))?;
        let _ = controller.refresh_hwnd();
        set_emergency_hwnd(Some(controller.hwnd()));
        let _ = controller.fix_and_hide();

        if let Some(s) = sample_hwnd(controller.hwnd(), &format!("{phase}_first_read")) {
            window_samples.push(s);
        }

        // Poll until the guidance banner populates or timeout expires.
        let mut guidance = None;
        while start.elapsed() < timeout && !stop.is_stopped() {
            let _ = controller.refresh_hwnd();
            if let Ok(Some(g)) = self.read_guidance_from_hwnd(controller.hwnd()) {
                guidance = Some(g);
                break;
            }
            if let Some(s) = sample_hwnd(controller.hwnd(), &format!("{phase}_wait_guidance")) {
                if s.onscreen {
                    window_samples.push(s);
                }
            }
            thread::sleep(POLL_SLICE);
        }

        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.controller = Some(controller);
        Ok(LaunchObservation {
            guidance,
            elapsed_ms,
            window_samples,
        })
    }

    fn read_guidance(&mut self) -> Result<Option<String>, String> {
        let Some(ref mut ctrl) = self.controller else {
            return Ok(None);
        };
        let _ = ctrl.refresh_hwnd();
        let hwnd = ctrl.hwnd();
        self.read_guidance_from_hwnd(hwnd)
    }

    fn sample_window_position(&mut self, phase: &str) -> Option<WindowSample> {
        let ctrl = self.controller.as_mut()?;
        let _ = ctrl.refresh_hwnd();
        sample_hwnd(ctrl.hwnd(), phase)
    }

    fn wait_and_sample_window(
        &mut self,
        phase: &str,
        duration: Duration,
        stop: &StopToken,
    ) -> Vec<WindowSample> {
        let mut samples = Vec::new();
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline && !stop.is_stopped() {
            if let Some(s) = self.sample_window_position(phase) {
                if s.onscreen || samples.is_empty() {
                    samples.push(s);
                }
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            thread::sleep(rem.min(SAMPLE_SLICE));
        }
        if let Some(s) = self.sample_window_position(&format!("{phase}_end")) {
            samples.push(s);
        }
        samples
    }

    fn include_microphone(&mut self) -> Result<bool, String> {
        let ctrl = self
            .controller
            .as_ref()
            .ok_or_else(|| "Live Captions is not running".to_string())?;
        ctrl.include_microphone().map_err(|e| e.to_string())
    }

    fn set_include_microphone(
        &mut self,
        phase: &str,
        on: bool,
    ) -> Result<Vec<WindowSample>, String> {
        let ctrl = self
            .controller
            .as_mut()
            .ok_or_else(|| "Live Captions is not running".to_string())?;
        let hwnd_raw = ctrl.hwnd().0 as isize;
        let phase_name = phase.to_string();
        let done = Arc::new(AtomicBool::new(false));
        let done_bg = Arc::clone(&done);

        // Concurrently sample window coordinates while Offscreen + P1b menu reveal/rehide runs
        // so Check 4 detects any transient on-screen flash.
        let sampler = thread::spawn(move || {
            let mut collected = Vec::new();
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            while !done_bg.load(Ordering::Acquire) {
                if let Some(s) = sample_hwnd(hwnd, &phase_name) {
                    if s.onscreen || collected.is_empty() {
                        collected.push(s);
                    }
                }
                thread::sleep(SAMPLE_SLICE);
            }
            collected
        });

        let res = ctrl.set_include_microphone(on).map_err(|e| e.to_string());
        done.store(true, Ordering::Release);
        let mut samples = sampler.join().unwrap_or_default();
        if let Some(s) = sample_hwnd(ctrl.hwnd(), &format!("{phase}_after")) {
            samples.push(s);
        }
        res?;
        Ok(samples)
    }

    fn close_launched(&mut self) -> Result<(), String> {
        self.reader.invalidate_cache();
        if let Some(mut ctrl) = self.controller.take() {
            ctrl.shutdown();
        }
        set_emergency_hwnd(None);
        // Wait briefly for Windows to finish tearing down LiveCaptionsDesktopWindow.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && find_live_captions_window().is_some() {
            thread::sleep(POLL_SLICE);
        }
        Ok(())
    }
}

fn sample_hwnd(hwnd: HWND, phase: &str) -> Option<WindowSample> {
    if hwnd.0.is_null() {
        return None;
    }
    // SAFETY: Querying window validity, visibility, iconic state, rect, and virtual screen metrics.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let visible = IsWindowVisible(hwnd).as_bool();
        let iconic = IsIconic(hwnd).as_bool();
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let vr = vx.saturating_add(vw);
        let vb = vy.saturating_add(vh);

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let intersects = width > 0
            && height > 0
            && rect.right > vx
            && rect.left < vr
            && rect.bottom > vy
            && rect.top < vb;
        let onscreen = visible && !iconic && intersects;

        Some(WindowSample {
            phase: phase.to_string(),
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            visible,
            iconic,
            onscreen,
        })
    }
}

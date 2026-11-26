//! Windows Live Captions availability check and first-run consent helper (`onboard-plan` 3.4, 4.6).
//!
//! Implements:
//! - L-1: [`live_captions_availability`] checking `%SystemRoot%\System32\LiveCaptions.exe`,
//!   Windows build number (`>= 22621`), and `HKCU\Software\Microsoft\LiveCaptions\UI\HasUserConsented`.
//! - L-2..L-4: [`ConsentHelper`] launching Live Captions visibly when not already running,
//!   polling consent + UIA caption-element readiness without touching buttons/mic/language, and
//!   closing Live Captions on [`ConsentHelper::finish`] only if this helper launched it.
//! - L-5: [`LIVE_CAPTIONS_MISSING_NOTICE`] constant for missing Live Captions fallback.

use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use log::{debug, warn};
use windows::core::w;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
};
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE};

use crate::controller::{find_live_captions_window, LIVE_CAPTIONS_EXE};
use crate::locale_reg::{query_reg_dword, query_reg_sz};
use crate::uia::UiaCaptionReader;

/// Minimum Windows 11 build number (22H2) that ships with Windows Live Captions (L-1).
pub const MIN_LIVE_CAPTIONS_BUILD: u32 = 22_621;

/// Registry value name (`REG_DWORD`) indicating whether the user completed Live Captions consent.
pub const HAS_USER_CONSENTED_VALUE: &str = "HasUserConsented";

/// User-facing notice shown when Windows Live Captions is unavailable (L-5).
pub const LIVE_CAPTIONS_MISSING_NOTICE: &str =
    "Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later). Only recording and playback work.";

const CLOSE_POLL_SLICE: Duration = Duration::from_millis(50);
const CLOSE_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

/// Availability of Windows Live Captions on the current machine and user account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveCaptionsAvailability {
    /// Live Captions is installed and the user has already consented.
    Ready,
    /// Live Captions is installed, but the user has not completed first-run consent yet.
    NeedsConsent,
    /// Live Captions is unavailable on this Windows installation (e.g. pre-Windows 11 22H2).
    Missing,
}

trait AvailabilityProbe {
    fn live_captions_exe_exists(&self) -> bool;
    fn windows_build_number(&self) -> Option<u32>;
    fn has_user_consented(&self) -> Option<u32>;
}

struct Win32AvailabilityProbe;

impl AvailabilityProbe for Win32AvailabilityProbe {
    fn live_captions_exe_exists(&self) -> bool {
        let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))
        else {
            return false;
        };
        let path = PathBuf::from(root).join("System32").join(LIVE_CAPTIONS_EXE);
        path.is_file()
    }

    fn windows_build_number(&self) -> Option<u32> {
        read_current_build_number()
    }

    fn has_user_consented(&self) -> Option<u32> {
        read_has_user_consented()
    }
}

fn live_captions_availability_with(probe: &dyn AvailabilityProbe) -> LiveCaptionsAvailability {
    if !probe.live_captions_exe_exists() {
        return LiveCaptionsAvailability::Missing;
    }
    match probe.windows_build_number() {
        Some(build) if build >= MIN_LIVE_CAPTIONS_BUILD => {}
        _ => return LiveCaptionsAvailability::Missing,
    }
    if probe.has_user_consented() == Some(1) {
        LiveCaptionsAvailability::Ready
    } else {
        LiveCaptionsAvailability::NeedsConsent
    }
}

/// Checks whether Windows Live Captions is installed and ready to run headlessly (L-1).
///
/// Returns:
/// - [`LiveCaptionsAvailability::Missing`] if `%SystemRoot%\System32\LiveCaptions.exe` does not
///   exist or Windows build (`CurrentBuildNumber`) is below `22621`.
/// - [`LiveCaptionsAvailability::NeedsConsent`] if
///   `HKCU\Software\Microsoft\LiveCaptions\UI\HasUserConsented` is not DWORD `1` (including absent).
/// - [`LiveCaptionsAvailability::Ready`] otherwise.
#[must_use]
pub fn live_captions_availability() -> LiveCaptionsAvailability {
    live_captions_availability_with(&Win32AvailabilityProbe)
}

fn read_current_build_number() -> Option<u32> {
    let mut hkey = HKEY::default();
    // SAFETY: Static null-terminated UTF-16 path opened read-only under `HKEY_LOCAL_MACHINE`.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        warn!("failed to open Windows CurrentVersion registry key: {status:?}");
        return None;
    }
    let result = query_reg_sz(hkey, w!("CurrentBuildNumber"));
    // SAFETY: `hkey` was opened successfully above and is closed once here.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    match result {
        Ok(Some(raw)) => raw.trim().parse::<u32>().ok(),
        Ok(None) => None,
        Err(err) => {
            warn!("failed to read CurrentBuildNumber: {err}");
            None
        }
    }
}

fn read_has_user_consented() -> Option<u32> {
    let mut hkey = HKEY::default();
    // SAFETY: Static null-terminated UTF-16 path opened read-only under `HKEY_CURRENT_USER`.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\LiveCaptions\\UI"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return None;
    }
    if status != ERROR_SUCCESS {
        warn!("failed to open LiveCaptions UI registry key: {status:?}");
        return None;
    }
    let result = query_reg_dword(hkey, w!("HasUserConsented"));
    // SAFETY: `hkey` was opened successfully above and is closed once here.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    match result {
        Ok(val) => val,
        Err(err) => {
            debug!("failed to read LiveCaptions HasUserConsented: {err}");
            None
        }
    }
}

/// Progress reported by [`ConsentHelper::poll`] while guiding the user through first-run consent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentProgress {
    /// Waiting for the user to accept the Live Captions consent prompt.
    WaitingForUser,
    /// Consent granted; waiting for speech model download and caption text block readiness.
    Preparing,
    /// Live Captions is ready for normal capture.
    Ready,
    /// The Live Captions window/process was closed before becoming ready.
    Closed,
}

trait ConsentBackend: Send {
    fn is_window_present(&mut self) -> bool;
    fn launch_visible(&mut self) -> Result<(), String>;
    fn has_launched_process_exited(&mut self) -> bool;
    fn has_user_consented(&mut self) -> bool;
    fn has_caption_element(&mut self) -> bool;
    fn close_launched(&mut self);
}

struct Win32ConsentBackend {
    child: Option<Child>,
}

impl Win32ConsentBackend {
    fn new() -> Self {
        Self { child: None }
    }
}

impl ConsentBackend for Win32ConsentBackend {
    fn is_window_present(&mut self) -> bool {
        find_live_captions_window().is_some()
    }

    fn launch_visible(&mut self) -> Result<(), String> {
        let child = match Command::new(LIVE_CAPTIONS_EXE).spawn() {
            Ok(child) => child,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err("Could not find the Live Captions executable.".to_string());
            }
            Err(err) => {
                return Err(format!("Could not start Live Captions: {err}"));
            }
        };
        self.child = Some(child);
        Ok(())
    }

    fn has_launched_process_exited(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        matches!(child.try_wait(), Ok(Some(_)))
    }

    fn has_user_consented(&mut self) -> bool {
        read_has_user_consented() == Some(1)
    }

    fn has_caption_element(&mut self) -> bool {
        let Some(hwnd) = find_live_captions_window() else {
            return false;
        };
        let reader = match UiaCaptionReader::new() {
            Ok(reader) => reader,
            Err(err) => {
                debug!("UiaCaptionReader init during consent poll failed: {err}");
                return false;
            }
        };
        reader.has_caption_or_ready_element(hwnd).unwrap_or(false)
    }

    fn close_launched(&mut self) {
        if let Some(hwnd) = find_live_captions_window() {
            // SAFETY: `hwnd` is the top-level Live Captions window launched by this helper.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let deadline = Instant::now() + CLOSE_WAIT_TIMEOUT;
            while Instant::now() < deadline {
                // SAFETY: `IsWindow` safely checks whether `hwnd` still refers to a live window.
                let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
                if !alive {
                    break;
                }
                thread::sleep(CLOSE_POLL_SLICE);
            }
        }
        if let Some(child) = self.child.as_mut() {
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        self.child = None;
    }
}

/// Helper that launches a visible Live Captions window for first-run consent and monitors readiness
/// (L-2 through L-4).
///
/// Never clicks buttons, hides the window, moves it off-screen, or touches microphone/language
/// settings (L-3). On [`ConsentHelper::finish`] (or drop), closes Live Captions only if this
/// helper launched it (L-4).
pub struct ConsentHelper {
    launched_by_us: bool,
    seen_window: bool,
    finished: bool,
    backend: Box<dyn ConsentBackend>,
}

impl fmt::Debug for ConsentHelper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConsentHelper")
            .field("launched_by_us", &self.launched_by_us)
            .field("seen_window", &self.seen_window)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl ConsentHelper {
    /// Starts monitoring (and visibly launching if not already running) Windows Live Captions.
    pub fn start() -> Result<Self, String> {
        Self::start_with(Box::new(Win32ConsentBackend::new()))
    }

    fn start_with(mut backend: Box<dyn ConsentBackend>) -> Result<Self, String> {
        if backend.is_window_present() {
            Ok(Self {
                launched_by_us: false,
                seen_window: true,
                finished: false,
                backend,
            })
        } else {
            backend.launch_visible()?;
            let seen_window = backend.is_window_present();
            Ok(Self {
                launched_by_us: true,
                seen_window,
                finished: false,
                backend,
            })
        }
    }

    /// Polls the current consent and speech-pack preparation progress (designed for ~500ms cadence).
    #[must_use]
    pub fn poll(&mut self) -> ConsentProgress {
        let window_present = self.backend.is_window_present();
        if window_present {
            self.seen_window = true;
        }

        if self.launched_by_us {
            if (self.backend.has_launched_process_exited() || self.seen_window) && !window_present {
                return ConsentProgress::Closed;
            }
        } else if !window_present {
            return ConsentProgress::Closed;
        }

        if !self.backend.has_user_consented() {
            return ConsentProgress::WaitingForUser;
        }

        if window_present && self.backend.has_caption_element() {
            ConsentProgress::Ready
        } else {
            ConsentProgress::Preparing
        }
    }

    /// Closes Live Captions only if this helper launched it (L-4).
    pub fn finish(mut self) {
        self.close_if_launched();
    }

    fn close_if_launched(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        if self.launched_by_us {
            self.backend.close_launched();
        }
    }
}

impl Drop for ConsentHelper {
    fn drop(&mut self) {
        self.close_if_launched();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    struct FakeProbe {
        exe_exists: bool,
        build: Option<u32>,
        consented: Option<u32>,
    }

    impl AvailabilityProbe for FakeProbe {
        fn live_captions_exe_exists(&self) -> bool {
            self.exe_exists
        }

        fn windows_build_number(&self) -> Option<u32> {
            self.build
        }

        fn has_user_consented(&self) -> Option<u32> {
            self.consented
        }
    }

    #[test]
    fn l_t1_live_captions_availability_covers_missing_needs_consent_and_ready() {
        // Missing when LiveCaptions.exe is absent even on a recent build with consent=1.
        let no_exe = FakeProbe {
            exe_exists: false,
            build: Some(26_100),
            consented: Some(1),
        };
        assert_eq!(
            live_captions_availability_with(&no_exe),
            LiveCaptionsAvailability::Missing
        );

        // Missing when Windows build is below 22621 (Win11 22H2) or unknown.
        let old_build = FakeProbe {
            exe_exists: true,
            build: Some(22_620),
            consented: Some(1),
        };
        assert_eq!(
            live_captions_availability_with(&old_build),
            LiveCaptionsAvailability::Missing
        );

        let unknown_build = FakeProbe {
            exe_exists: true,
            build: None,
            consented: Some(1),
        };
        assert_eq!(
            live_captions_availability_with(&unknown_build),
            LiveCaptionsAvailability::Missing
        );

        // NeedsConsent on build >= 22621 with exe present when HasUserConsented is absent or != 1.
        let absent_consent = FakeProbe {
            exe_exists: true,
            build: Some(22_621),
            consented: None,
        };
        assert_eq!(
            live_captions_availability_with(&absent_consent),
            LiveCaptionsAvailability::NeedsConsent
        );

        let zero_consent = FakeProbe {
            exe_exists: true,
            build: Some(22_621),
            consented: Some(0),
        };
        assert_eq!(
            live_captions_availability_with(&zero_consent),
            LiveCaptionsAvailability::NeedsConsent
        );

        let non_one_consent = FakeProbe {
            exe_exists: true,
            build: Some(26_100),
            consented: Some(2),
        };
        assert_eq!(
            live_captions_availability_with(&non_one_consent),
            LiveCaptionsAvailability::NeedsConsent
        );

        // Ready when exe exists, build >= 22621, and HasUserConsented == 1.
        let ready = FakeProbe {
            exe_exists: true,
            build: Some(22_621),
            consented: Some(1),
        };
        assert_eq!(
            live_captions_availability_with(&ready),
            LiveCaptionsAvailability::Ready
        );
    }

    #[derive(Debug, Default)]
    struct FakeConsentState {
        window_present: bool,
        launched_exited: bool,
        consented: bool,
        caption_element: bool,
        launch_error: Option<String>,
        launch_calls: usize,
        close_calls: usize,
    }

    struct FakeConsentBackend {
        state: Arc<Mutex<FakeConsentState>>,
    }

    impl FakeConsentBackend {
        fn new(state: Arc<Mutex<FakeConsentState>>) -> Self {
            Self { state }
        }
    }

    impl ConsentBackend for FakeConsentBackend {
        fn is_window_present(&mut self) -> bool {
            self.state.lock().unwrap().window_present
        }

        fn launch_visible(&mut self) -> Result<(), String> {
            let mut st = self.state.lock().unwrap();
            st.launch_calls += 1;
            if let Some(ref err) = st.launch_error {
                return Err(err.clone());
            }
            Ok(())
        }

        fn has_launched_process_exited(&mut self) -> bool {
            self.state.lock().unwrap().launched_exited
        }

        fn has_user_consented(&mut self) -> bool {
            self.state.lock().unwrap().consented
        }

        fn has_caption_element(&mut self) -> bool {
            self.state.lock().unwrap().caption_element
        }

        fn close_launched(&mut self) {
            let mut st = self.state.lock().unwrap();
            st.close_calls += 1;
            st.window_present = false;
            st.launched_exited = true;
        }
    }

    #[test]
    fn l_t2_consent_helper_launches_transitions_and_closes_only_when_launched_by_us() {
        // Case 1: Not running at start -> launches visibly, transitions WaitingForUser -> Preparing -> Ready,
        // and finish() closes Live Captions exactly once.
        let state = Arc::new(Mutex::new(FakeConsentState::default()));
        let mut helper =
            ConsentHelper::start_with(Box::new(FakeConsentBackend::new(Arc::clone(&state))))
                .expect("start launched helper");
        assert_eq!(state.lock().unwrap().launch_calls, 1);

        // Window has not appeared yet while child process is still starting -> WaitingForUser (not Closed).
        assert_eq!(helper.poll(), ConsentProgress::WaitingForUser);

        // Window appears, user has not consented yet.
        state.lock().unwrap().window_present = true;
        assert_eq!(helper.poll(), ConsentProgress::WaitingForUser);

        // User consents, speech pack still downloading (no UIA caption element yet).
        state.lock().unwrap().consented = true;
        assert_eq!(helper.poll(), ConsentProgress::Preparing);

        // UIA caption element appears -> Ready.
        state.lock().unwrap().caption_element = true;
        assert_eq!(helper.poll(), ConsentProgress::Ready);

        helper.finish();
        assert_eq!(state.lock().unwrap().close_calls, 1);

        // Case 2: Already running at start -> does NOT launch, transitions cleanly, and finish() does NOT close.
        let existing_state = Arc::new(Mutex::new(FakeConsentState {
            window_present: true,
            ..Default::default()
        }));
        let mut existing = ConsentHelper::start_with(Box::new(FakeConsentBackend::new(
            Arc::clone(&existing_state),
        )))
        .expect("start existing helper");
        assert_eq!(existing_state.lock().unwrap().launch_calls, 0);
        assert_eq!(existing.poll(), ConsentProgress::WaitingForUser);

        existing_state.lock().unwrap().consented = true;
        assert_eq!(existing.poll(), ConsentProgress::Preparing);

        existing_state.lock().unwrap().caption_element = true;
        assert_eq!(existing.poll(), ConsentProgress::Ready);

        existing.finish();
        assert_eq!(existing_state.lock().unwrap().close_calls, 0);
    }

    #[test]
    fn l_t2_consent_helper_reports_closed_when_process_or_window_disappears() {
        // Launched by us: process exits before window ever appears -> Closed.
        let exited_early = Arc::new(Mutex::new(FakeConsentState::default()));
        let mut h1 =
            ConsentHelper::start_with(Box::new(FakeConsentBackend::new(Arc::clone(&exited_early))))
                .expect("start h1");
        assert_eq!(h1.poll(), ConsentProgress::WaitingForUser);
        exited_early.lock().unwrap().launched_exited = true;
        assert_eq!(h1.poll(), ConsentProgress::Closed);
        drop(h1);
        assert_eq!(exited_early.lock().unwrap().close_calls, 1);

        // Launched by us: window appears then user closes it -> Closed.
        let closed_midway = Arc::new(Mutex::new(FakeConsentState::default()));
        let mut h2 = ConsentHelper::start_with(Box::new(FakeConsentBackend::new(Arc::clone(
            &closed_midway,
        ))))
        .expect("start h2");
        closed_midway.lock().unwrap().window_present = true;
        assert_eq!(h2.poll(), ConsentProgress::WaitingForUser);
        closed_midway.lock().unwrap().window_present = false;
        assert_eq!(h2.poll(), ConsentProgress::Closed);
        h2.finish();
        assert_eq!(closed_midway.lock().unwrap().close_calls, 1);

        // Already running: window closes before ready -> Closed, finish() never closes.
        let pre_existing = Arc::new(Mutex::new(FakeConsentState {
            window_present: true,
            ..Default::default()
        }));
        let mut h3 =
            ConsentHelper::start_with(Box::new(FakeConsentBackend::new(Arc::clone(&pre_existing))))
                .expect("start h3");
        assert_eq!(h3.poll(), ConsentProgress::WaitingForUser);
        pre_existing.lock().unwrap().window_present = false;
        assert_eq!(h3.poll(), ConsentProgress::Closed);
        h3.finish();
        assert_eq!(pre_existing.lock().unwrap().close_calls, 0);

        // Launch failure propagates error cleanly.
        let fail_state = Arc::new(Mutex::new(FakeConsentState {
            launch_error: Some("spawn failed".to_string()),
            ..Default::default()
        }));
        let err = ConsentHelper::start_with(Box::new(FakeConsentBackend::new(fail_state)))
            .expect_err("expected launch failure");
        assert!(err.contains("spawn failed"));
    }

    #[test]
    fn l_1_current_machine_registry_read_only_check_returns_ready() {
        // Read-only verification on this Windows 11 PC (plan 4.6 L-1 notes HasUserConsented = 1).
        let availability = live_captions_availability();
        assert_eq!(availability, LiveCaptionsAvailability::Ready);
    }
}

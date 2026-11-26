//! Windows Live Captions availability check and first-run consent helper (`onboard-plan` 3.4).
//!
//! M0 provides the contract types and placeholder implementations; M1 (W9) implements the
//! Windows version/registry check and interactive consent watcher (section 4.6 L-1..L-5).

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

/// Checks whether Windows Live Captions is installed and ready to run headlessly.
///
/// M0 placeholder: always returns [`LiveCaptionsAvailability::Ready`].
#[must_use]
pub fn live_captions_availability() -> LiveCaptionsAvailability {
    LiveCaptionsAvailability::Ready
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

/// Helper that launches a visible Live Captions window for first-run consent and monitors readiness.
///
/// M0 placeholder: `start` succeeds without launching anything and `poll` immediately returns
/// [`ConsentProgress::Ready`].
#[derive(Debug)]
pub struct ConsentHelper {
    _launched_by_us: bool,
}

impl ConsentHelper {
    /// Starts monitoring (and visibly launching if not already running) Windows Live Captions.
    pub fn start() -> Result<Self, String> {
        Ok(Self {
            _launched_by_us: false,
        })
    }

    /// Polls the current consent and speech-pack preparation progress.
    #[must_use]
    pub fn poll(&mut self) -> ConsentProgress {
        ConsentProgress::Ready
    }

    /// Closes Live Captions only if this helper launched it.
    pub fn finish(self) {}
}

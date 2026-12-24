//! Headless runtime orchestration for standalone voice dictation (`rtt dictate`,
//! `docs/dictate-plan.md` v5).

use std::collections::HashSet;
use std::path::Path;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

use rtt_audio::WasapiActivityMeter;
use rtt_core::{Lang, SecretText, StopToken, SystemClock};
use rtt_session_core::{ActivityMeter, CaptureSource, SpeakerParams};
use rtt_stt::transcribe_soniox_utterance_with_updates;
pub use rtt_stt::{DictationError, DictationOptions, DictationResult, DictationUpdate};

use crate::credential::{resolve_soniox_key, SonioxCredentialStore};

/// Dedicated Windows named mutex for `rtt dictate`, separate from the main `rtt` TUI so both
/// can run side by side without interfering.
pub const DICTATE_MUTEX_NAME: &str = "Local\\RTT_Dictate_SingleInstance_v1";

/// Resolves the Soniox API key from Windows Credential Manager or `SONIOX_API_KEY`.
pub fn resolve_dictate_key() -> Result<SecretText, String> {
    resolve_soniox_key(&SonioxCredentialStore).0.ok_or_else(|| {
        "Soniox API key is not set. Save one in `rtt` F1 Settings or set SONIOX_API_KEY."
            .to_string()
    })
}

/// Loads Soniox dictation options (model + `glossary.json` terms) from `<data_dir>`.
///
/// The 50-term protocol cap is applied once inside `SonioxProtocolState::init`.
#[must_use]
pub fn load_dictate_options(data_dir: &Path, translate_to: Option<Lang>) -> DictationOptions {
    let cfg = rtt_store::load_config(data_dir).config;
    let glossary = rtt_store::load_glossary(data_dir).entries;

    let model = if cfg.stt_model.starts_with("stt-rt-") {
        cfg.stt_model
    } else {
        String::new()
    };

    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for entry in glossary {
        let term = entry.term.trim();
        if !term.is_empty() && seen.insert(term.to_ascii_lowercase()) {
            terms.push(term.to_string());
        }
    }

    DictationOptions {
        model,
        terms,
        translate_to: translate_to.map(Lang::soniox_code),
        max_endpoint_delay_ms: None,
    }
}

/// Live microphone capture + Soniox streaming utterance with both app-wide and per-utterance
/// cancellation tokens (F1).
pub struct ActiveUtterance {
    meter: WasapiActivityMeter,
    utterance_stop: StopToken,
    worker: JoinHandle<Result<DictationResult, DictationError>>,
}

/// Stopped capture whose Soniox stream is finalizing on a background worker thread.
pub struct PendingUtterance {
    worker: JoinHandle<Result<DictationResult, DictationError>>,
    capture_error: Option<String>,
}

impl ActiveUtterance {
    /// Opens the default microphone (`MicOnly`) and begins streaming audio to Soniox immediately.
    pub fn start(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<Self, String> {
        Self::start_inner(api_key, options, app_stop, None)
    }

    /// Same as [`ActiveUtterance::start`], also returning live transcript updates. The receiver
    /// disconnects once the STT worker exits.
    pub fn start_streaming(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
    ) -> Result<(Self, mpsc::Receiver<DictationUpdate>), String> {
        let (tx, rx) = mpsc::channel();
        let utterance = Self::start_inner(api_key, options, app_stop, Some(tx))?;
        Ok((utterance, rx))
    }

    fn start_inner(
        api_key: SecretText,
        options: DictationOptions,
        app_stop: StopToken,
        updates: Option<mpsc::Sender<DictationUpdate>>,
    ) -> Result<Self, String> {
        let meter = WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock));
        let audio_rx = meter
            .subscribe_stt_audio_for(CaptureSource::Microphone)
            .ok_or_else(|| "Could not subscribe to microphone audio stream".to_string())?;
        meter
            .start_mic_only()
            .map_err(|err| format!("Could not open default microphone: {err}"))?;

        let utterance_stop = StopToken::new();
        let worker_utterance_stop = utterance_stop.clone();
        let worker = thread::Builder::new()
            .name("rtt-dictate-stt".to_string())
            .spawn(move || {
                transcribe_soniox_utterance_with_updates(
                    api_key,
                    &options,
                    audio_rx,
                    &app_stop,
                    &worker_utterance_stop,
                    updates,
                )
            })
            .map_err(|err| {
                meter.stop();
                format!("Could not spawn dictation worker: {err}")
            })?;

        Ok(Self {
            meter,
            utterance_stop,
            worker,
        })
    }

    /// Returns the token that cancels only this utterance, for use from another thread.
    #[must_use]
    pub fn cancel_token(&self) -> StopToken {
        self.utterance_stop.clone()
    }

    /// Returns `true` if this utterance was cancelled, the microphone failed/dropped frames, or
    /// the STT worker already exited early while recording is still active.
    #[must_use]
    pub fn has_early_failure(&self) -> bool {
        self.utterance_stop.is_stopped()
            || self.meter.has_mic_capture_loss()
            || self.worker.is_finished()
    }

    /// Stops microphone capture, drains trailing `< 20ms` audio, reads final capture loss after
    /// joining the meter worker, releases the microphone for the next utterance, and triggers
    /// Soniox EOF by closing the audio channel.
    pub fn stop_capture(self) -> PendingUtterance {
        self.meter.stop();
        let capture_error = self.read_capture_error();
        // Dropping `meter` closes `mic_stt_tx`, signaling EOF to `transcribe_soniox_utterance`.
        drop(self.meter);
        PendingUtterance {
            worker: self.worker,
            capture_error,
        }
    }

    /// Cancels only this utterance (without stopping the whole CLI) and returns immediately with
    /// the capture/worker error if already available, avoiding main-loop stalls (F1).
    pub fn abort(self) -> Option<String> {
        self.utterance_stop.stop();
        self.meter.stop();
        let capture_error = self.read_capture_error();
        drop(self.meter);
        if self.worker.is_finished() {
            if let Ok(Err(DictationError::Failed(msg))) = self.worker.join() {
                return capture_error.or(Some(msg));
            }
        }
        capture_error
    }

    /// Aborts this utterance during full CLI shutdown and joins its worker thread.
    pub fn cancel(self) {
        self.utterance_stop.stop();
        self.meter.stop();
        drop(self.meter);
        let _ = self.worker.join();
    }

    fn read_capture_error(&self) -> Option<String> {
        if let Some(err) = self.meter.take_failure() {
            Some(format!("Microphone capture failed: {err}"))
        } else if self.meter.has_mic_capture_loss() {
            Some("Microphone frames were dropped during capture".to_string())
        } else {
            None
        }
    }
}

impl PendingUtterance {
    /// Returns `true` once the STT worker has exited, so [`PendingUtterance::wait`] will not block.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    /// Waits for Soniox finalization and enforces that capture loss takes priority over empty
    /// audio (`audio_ms == 0`).
    pub fn wait(self) -> Result<DictationResult, DictationError> {
        let worker_res = match self.worker.join() {
            Ok(res) => res,
            Err(_) => Err(DictationError::Failed(
                "Dictation worker panicked".to_string(),
            )),
        };

        if let Err(DictationError::Cancelled) = &worker_res {
            return Err(DictationError::Cancelled);
        }
        if let Some(err) = self.capture_error {
            return Err(DictationError::Failed(err));
        }
        worker_res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn load_dictate_options_loads_glossary_ignores_non_soniox_models_and_maps_target_lang() {
        let tmp = std::env::temp_dir().join(format!("rtt_dictate_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(
            tmp.join("config.json"),
            r#"{"stt_model": "gpt-4o-mini-transcribe"}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.join("glossary.json"),
            r#"["rtt-uicommon", "Soniox", "soniox"]"#,
        )
        .unwrap();

        let opts = load_dictate_options(&tmp, Some(Lang::En));
        assert_eq!(opts.model, "");
        assert_eq!(opts.terms, vec!["rtt-uicommon", "Soniox"]);
        assert_eq!(opts.translate_to, Some("en"));
        assert_eq!(opts.max_endpoint_delay_ms, None);

        std::fs::write(tmp.join("config.json"), r#"{"stt_model": "stt-rt-v6"}"#).unwrap();
        let opts2 = load_dictate_options(&tmp, None);
        assert_eq!(opts2.model, "stt-rt-v6");
        assert_eq!(opts2.translate_to, None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pending_utterance_prioritizes_capture_error_over_empty_audio_result() {
        let worker = thread::spawn(|| {
            Ok(DictationResult {
                text: String::new(),
                audio_ms: 0,
            })
        });
        let pending = PendingUtterance {
            worker,
            capture_error: Some("Microphone frames were dropped during capture".to_string()),
        };
        assert!(matches!(pending.wait(), Err(DictationError::Failed(_))));

        // Cancellation still beats capture error during Ctrl+C shutdown.
        let worker_cancel = thread::spawn(|| Err(DictationError::Cancelled));
        let pending_cancel = PendingUtterance {
            worker: worker_cancel,
            capture_error: Some("capture error".to_string()),
        };
        assert_eq!(pending_cancel.wait(), Err(DictationError::Cancelled));
    }

    #[test]
    fn f1_abort_cancels_single_utterance_without_blocking_or_stopping_app() {
        let app_stop = StopToken::new();
        let utterance_stop = StopToken::new();
        let u_clone = utterance_stop.clone();
        let worker = thread::spawn(move || {
            // Simulate a stalled network loop that checks `utterance_stop`.
            while !u_clone.is_stopped() {
                thread::sleep(Duration::from_millis(10));
            }
            Err(DictationError::Cancelled)
        });
        let utterance = ActiveUtterance {
            meter: WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock)),
            utterance_stop: utterance_stop.clone(),
            worker,
        };

        let started = Instant::now();
        let _ = utterance.abort();
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(utterance_stop.is_stopped());
        assert!(!app_stop.is_stopped());

        // Finished STT worker error is returned immediately without blocking.
        let finished_worker =
            thread::spawn(|| Err(DictationError::Failed("auth rejected".to_string())));
        while !finished_worker.is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
        let failed = ActiveUtterance {
            meter: WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock)),
            utterance_stop: StopToken::new(),
            worker: finished_worker,
        };
        assert_eq!(failed.abort(), Some("auth rejected".to_string()));
    }

    #[test]
    fn cancel_token_reports_early_failure_while_worker_is_still_running() {
        let (release, wait_release) = mpsc::channel::<()>();
        let utterance = ActiveUtterance {
            meter: WasapiActivityMeter::new(SpeakerParams::default(), Arc::new(SystemClock)),
            utterance_stop: StopToken::new(),
            worker: thread::spawn(move || {
                let _ = wait_release.recv();
                Err(DictationError::Cancelled)
            }),
        };
        assert!(!utterance.has_early_failure());
        utterance.cancel_token().stop();
        assert!(!utterance.worker.is_finished());
        assert!(utterance.has_early_failure());
        drop(release);
        utterance.cancel();
    }

    #[test]
    fn pending_utterance_is_finished_once_worker_exits() {
        let (release, wait_release) = mpsc::channel::<()>();
        let pending = PendingUtterance {
            worker: thread::spawn(move || {
                let _ = wait_release.recv();
                Err(DictationError::Cancelled)
            }),
            capture_error: None,
        };
        assert!(!pending.is_finished());
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pending.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(pending.is_finished());
        assert_eq!(pending.wait(), Err(DictationError::Cancelled));
    }
}

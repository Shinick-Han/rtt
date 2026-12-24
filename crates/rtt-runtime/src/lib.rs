#![warn(missing_docs)]

//! Headless RTT runtime assembly, single-instance guard, rotating file logging,
//! thread panic supervision, and startup wiring for `rtt`.

pub mod app;
pub mod assembly;
pub mod credential;
pub mod dictate;
pub mod gate;
pub mod logging;
pub mod panic_guard;
/// Loopback server and `tailcat` sidecar for `rtt dictate --remote`.
pub mod remote;
pub mod runtime;
pub mod single_instance;
pub mod startup;
pub mod usage;

pub use credential::{
    resolve_soniox_key, CredentialKeyStore, SonioxCredentialStore, SONIOX_CREDENTIAL_TARGET,
};
pub use gate::{SharedEngineGate, CAPTION_GATE_DEBOUNCE};
pub use usage::{format_usage_report, format_usage_report_for_data_dir, UsageReport};

/// Workspace package version displayed in the Settings tab and `--version` output (`onboard-plan` 3.4).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

use std::path::PathBuf;

/// Environment variable overriding the default RTT data directory (`%LOCALAPPDATA%\RTT`).
///
/// Intended for isolated testing and manual verification without touching the user's live data.
pub const DATA_DIR_ENV: &str = "RTT_DATA_DIR";

/// Environment variable overriding the default live Markdown save directory
/// (`<Documents>\RTT\Saved`).
///
/// Intended for isolated headless tests so `Documents\RTT\Saved` is never touched.
pub const SAVED_DIR_ENV: &str = "RTT_SAVED_DIR";

/// Resolves an optional saved-transcripts directory override from [`SAVED_DIR_ENV`].
#[must_use]
pub fn resolve_saved_dir_override() -> Option<PathBuf> {
    let env_override = std::env::var(SAVED_DIR_ENV).ok();
    resolve_saved_dir_override_from(env_override.as_deref())
}

/// Pure helper backing [`resolve_saved_dir_override`] for deterministic testing.
#[must_use]
pub fn resolve_saved_dir_override_from(env_override: Option<&str>) -> Option<PathBuf> {
    let raw = env_override?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Resolves the runtime data directory:
/// 1. `RTT_DATA_DIR` environment variable if set and non-empty.
/// 2. `%LOCALAPPDATA%\RTT` via [`rtt_store::default_data_dir`].
/// 3. `<temp_dir>\RTT` as a last-resort fallback.
#[must_use]
pub fn resolve_data_dir() -> PathBuf {
    let env_override = std::env::var(DATA_DIR_ENV).ok();
    resolve_data_dir_from(env_override.as_deref(), rtt_store::default_data_dir())
}

/// Pure helper backing [`resolve_data_dir`] for deterministic testing.
#[must_use]
pub fn resolve_data_dir_from(
    env_override: Option<&str>,
    store_default: Option<PathBuf>,
) -> PathBuf {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    store_default.unwrap_or_else(|| std::env::temp_dir().join("RTT"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_data_dir_prefers_non_empty_override_then_store_default() {
        let custom = resolve_data_dir_from(
            Some("  C:\\temp\\rtt-custom  "),
            Some(PathBuf::from("C:\\ignored")),
        );
        assert_eq!(custom, PathBuf::from("C:\\temp\\rtt-custom"));

        let from_default =
            resolve_data_dir_from(Some("   "), Some(PathBuf::from("C:\\Users\\x\\RTT")));
        assert_eq!(from_default, PathBuf::from("C:\\Users\\x\\RTT"));

        let fallback = resolve_data_dir_from(None, None);
        assert_eq!(fallback, std::env::temp_dir().join("RTT"));
    }
}

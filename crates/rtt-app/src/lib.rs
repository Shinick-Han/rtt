#![warn(missing_docs)]

//! RTT desktop application assembly, single-instance guard, rotating file logging,
//! thread panic supervision, and startup wiring (T0.7–T0.10).

pub mod logging;
pub mod panic_guard;
pub mod runtime;
pub mod single_instance;
pub mod startup;

use std::path::PathBuf;

/// Default RTT runtime data directory (`%LOCALAPPDATA%\RTT`).
///
/// Falls back to `<temp_dir>\RTT` if `LOCALAPPDATA` is unset or empty.
#[must_use]
pub fn default_data_dir() -> PathBuf {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("RTT");
        }
    }
    std::env::temp_dir().join("RTT")
}

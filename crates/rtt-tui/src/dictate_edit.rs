//! Interactive terminal draft editor for `rtt dictate --edit` (`docs/dictate-live-edit-plan.md` v4).

use std::path::Path;

use crate::cli::DictateCliArgs;

/// Runs the standalone `rtt dictate --edit` interactive draft editor until `Ctrl+C`.
pub fn run_dictate_edit_cli(_data_dir: &Path, _args: &DictateCliArgs) -> Result<(), String> {
    Err("rtt dictate --edit is not implemented yet".to_string())
}

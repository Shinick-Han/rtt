#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! RTT single-executable entrypoint (M2 assembly skeleton).
//!
//! Full wiring of `rtt-captions`, `rtt-ui`, `rtt-store`, and `rtt-pipeline` will be
//! connected once W1, W3, and W4 branches are merged.

use std::process::ExitCode;

use log::LevelFilter;
use rtt_app::default_data_dir;
use rtt_app::logging::init_file_logger;
use rtt_app::single_instance::{
    focus_existing_window, InstanceAcquire, SingleInstanceGuard, DEFAULT_WINDOW_TITLE,
};

fn main() -> ExitCode {
    let _instance_guard = match SingleInstanceGuard::acquire_default() {
        Ok(InstanceAcquire::Acquired(guard)) => guard,
        Ok(InstanceAcquire::AlreadyRunning) => {
            let _ = focus_existing_window(DEFAULT_WINDOW_TITLE);
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("RTT failed to initialize single-instance guard: {err}");
            return ExitCode::FAILURE;
        }
    };

    let log_path = default_data_dir().join("rtt.log");
    if let Err(err) = init_file_logger(&log_path, LevelFilter::Info) {
        eprintln!("RTT failed to initialize logger: {err}");
    }

    log::info!(
        target: "rtt_app",
        "RTT skeleton started (awaiting W1/W3/W4 integration)"
    );
    ExitCode::SUCCESS
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! RTT single-executable desktop entrypoint (T0.7–T0.10).
//!
//! Connects `rtt-captions` (`LiveCaptionsSource`), `rtt-store`, `rtt-llm`,
//! `rtt-pipeline`, and `rtt-ui`.

use std::process::ExitCode;

use log::LevelFilter;
use rtt_app::assembly::run_desktop_app;
use rtt_app::logging::init_file_logger;
use rtt_app::resolve_data_dir;
use rtt_app::single_instance::{
    focus_existing_window, InstanceAcquire, SingleInstanceGuard, DEFAULT_WINDOW_TITLE,
};
use rtt_captions::LiveCaptionsSource;
use rtt_llm::KeySource;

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

    let data_dir = resolve_data_dir();
    let log_path = data_dir.join("rtt.log");
    if let Err(err) = init_file_logger(&log_path, LevelFilter::Info) {
        eprintln!("RTT failed to initialize logger: {err}");
    }

    log::info!(
        target: "rtt_app",
        "starting RTT (data_dir={})",
        data_dir.display()
    );

    match run_desktop_app(&data_dir, KeySource::System, |config| {
        Box::new(LiveCaptionsSource::from_config(config))
    }) {
        Ok(()) => {
            log::info!(target: "rtt_app", "RTT exited cleanly");
            ExitCode::SUCCESS
        }
        Err(err) => {
            log::error!(target: "rtt_app", "RTT exited with error: {err}");
            eprintln!("RTT exited with error: {err}");
            ExitCode::FAILURE
        }
    }
}

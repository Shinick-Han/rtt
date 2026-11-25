#![warn(missing_docs)]

//! RTT desktop application entrypoint and Slint wiring, re-exporting headless
//! runtime modules from [`rtt_runtime`].

pub mod assembly;

pub use rtt_runtime::{
    default_data_dir, logging, panic_guard, resolve_data_dir, resolve_data_dir_from, runtime,
    single_instance, startup, DATA_DIR_ENV,
};

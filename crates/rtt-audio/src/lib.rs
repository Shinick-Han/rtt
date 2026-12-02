#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Audio capture (WASAPI loopback/microphone) and playback (`rodio` + `symphonia`)
//! implementing the `rtt-session-core` audio traits (`session-plan.md` 4.3).

pub mod activity;
pub mod convert;
pub mod encoder;
pub mod error;
pub mod level;
pub mod meter;
pub mod pcm_ring;
pub mod player;
pub mod recorder;
pub mod ring;
pub mod timing;
pub mod writer;

pub use meter::WasapiActivityMeter;
pub use player::{is_supported_extension, RodioPlayer, SUPPORTED_EXTENSIONS};
pub use recorder::WasapiRecorder;

#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Audio capture (WASAPI loopback/microphone) and playback (`rodio` + `symphonia`)
//! for the RTT terminal application.

pub mod convert;
pub mod encoder;
pub mod error;
pub mod level;
pub mod ring;
pub mod timing;
pub mod writer;

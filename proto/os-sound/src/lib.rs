//! os-sound: the UI sound engine (design §7).
//!
//! - `bank`: the cue palette, its loudness targets and recipes (`TARGETS` is the cue list).
//! - `synth`: synthesis primitives; `loudness`: the measures the bank is normalised with.
//! - `gate`: the quiet/full/off policy and the rate limits.
//! - `player`: the mixer; `output`: the device; `engine`: the thread behind the `Sound` handle.
//!
//! The shell keeps one `Sound` and calls `play` for each fx event; nothing here blocks the caller.
pub mod bank;
mod engine;
pub mod gate;
pub mod loudness;
mod output;
mod player;
pub mod settings;
mod synth;

pub use bank::{Cue, TARGETS};
pub use engine::Sound;
pub use gate::Context;
pub use settings::{Mode, Settings};

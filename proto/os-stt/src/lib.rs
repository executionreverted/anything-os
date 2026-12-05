//! os-stt: on-device speech to text. Everything here is plain Rust without dependencies, so the shell
//! and Settings use it without building whisper.cpp:
//! - `catalog`: the speech models one can download (per language and machine), where they live and
//!   whether they are there;
//! - `lang`: the languages dictation speaks;
//! - `model`: checks a model file's header before anything uses it;
//! - `settings`: what dictation reads from settings.json (the language, the model);
//! - `wav`: a recording as 16 kHz mono samples (what whisper wants);
//! - `args`: the command line;
//! - `wire`: the one-line protocol of `os-stt --serve` over a unix socket in $XDG_RUNTIME_DIR;
//! - `client`: asks the server, starts it when it is not running, and falls back to a one-shot run.
//!
//! The binary (src/main.rs, feature `engine`) runs whisper.cpp on the CPU. No audio and no text ever
//! leaves the machine: the only network use anywhere in dictation is the one-time model download that
//! Settings does.
pub mod args;
pub mod catalog;
pub mod lang;
pub mod model;
pub mod settings;
#[cfg(unix)]
pub mod client;
pub mod wav;
pub mod wire;

/// Threads for whisper: every core up to 8 (more brings little and starves the UI).
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8)
}

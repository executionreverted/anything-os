//! Hardware that Settings, the top bar and first-run setup all set up: the monitors' modes through the
//! compositor (`hyprctl`, display.rs) and Wi-Fi through NetworkManager (`nmcli`, wifi.rs). One
//! implementation, so the three never drift apart. Everything that runs a program blocks: callers run it
//! off their UI thread. The parsers and the decisions are pure and tested on fixtures.
pub mod cmd;
pub mod display;
pub mod wifi;

pub use wifi::wipe;

/// The home folder ($HOME).
pub(crate) fn home_dir() -> std::path::PathBuf {
    std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
}

//! Where the OS is installed: the one place every crate takes its program and data paths from.
//! A crate includes this file as a module (no dependency, no Cargo.lock entry):
//!     #[path = "../../prefix.rs"]
//!     mod prefix;
//! The prefix is fixed at build time: `OS_PREFIX=/opt/os cargo build` moves every path; unset, it is the
//! default below. Shell scripts follow the same rule (`${OS_PREFIX:-<default>}`); static files (systemd
//! units, polkit actions, .desktop entries, the Hyprland config) name the default prefix literally, and
//! image/check-prefix.sh keeps all of them in step.
//!   <prefix>/bin/<name>          programs and the session scripts
//!   <prefix>/sbin/<name>         root helpers (pkexec, systemd)
//!   <prefix>/share/<rel>         desktop entries, mime types
#![allow(dead_code)]

pub const PREFIX: &str = match option_env!("OS_PREFIX") {
    Some(p) => p,
    None => "/usr/local",
};

/// A program or session script: `<prefix>/bin/<name>`.
pub fn bin(name: &str) -> String {
    format!("{PREFIX}/bin/{name}")
}

/// A root helper reached through pkexec or a system unit: `<prefix>/sbin/<name>`.
pub fn helper(name: &str) -> String {
    format!("{PREFIX}/sbin/{name}")
}

/// Shared data: `<prefix>/share/<rel>`.
pub fn share(rel: &str) -> String {
    format!("{PREFIX}/share/{rel}")
}

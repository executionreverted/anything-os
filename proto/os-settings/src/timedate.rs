//! Date and time through systemd-timedated (`timedatectl`). Changing the time zone or NTP is a
//! privileged call that polkit authorizes; without a polkit agent in the session it is refused, and
//! Settings offers to run the same command with sudo in a terminal instead.
use crate::sys::{run_for, CmdErr};

#[derive(Clone, Debug, PartialEq)]
pub struct TimeInfo {
    pub zone: String,
    pub ntp: bool,
    pub can_ntp: bool,
    pub synced: bool,
}

pub fn load() -> Result<TimeInfo, CmdErr> {
    Ok(parse_show(&run_for("timedatectl", &["show"], 5)?))
}

pub fn parse_show(text: &str) -> TimeInfo {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").trim().to_string();
    TimeInfo { zone: get("Timezone"), ntp: get("NTP") == "yes", can_ntp: get("CanNTP") == "yes", synced: get("NTPSynchronized") == "yes" }
}

pub fn zones() -> Vec<String> {
    run_for("timedatectl", &["list-timezones"], 5).map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// The timedatectl arguments for a change (also shown in the terminal fallback).
pub fn zone_args(zone: &str) -> Vec<String> {
    vec!["set-timezone".into(), zone.into()]
}

pub fn ntp_args(on: bool) -> Vec<String> {
    vec!["set-ntp".into(), if on { "true" } else { "false" }.into()]
}

/// Runs a change; polkit decides.
pub fn change(args: &[String]) -> Result<(), CmdErr> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    run_for("timedatectl", &a, 30).map(|_| ())
}

/// polkit refused because nobody could be asked for a password.
pub fn needs_auth(err: &str) -> bool {
    let e = err.to_lowercase();
    e.contains("authentication") || e.contains("not authorized") || e.contains("access denied")
}

/// The terminal fallback: the same change with sudo (asks for the user's password there).
pub fn sudo_script(args: &[String]) -> String {
    format!("sudo timedatectl {}", args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "))
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+.".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_and_fallback() {
        let t = parse_show("Timezone=Europe/Istanbul\nLocalRTC=no\nCanNTP=yes\nNTP=yes\nNTPSynchronized=no\n");
        assert_eq!(t, TimeInfo { zone: "Europe/Istanbul".into(), ntp: true, can_ntp: true, synced: false });
        assert_eq!(sudo_script(&zone_args("America/Argentina/Buenos_Aires")), "sudo timedatectl set-timezone America/Argentina/Buenos_Aires");
        assert_eq!(shell_quote("a b'c"), "'a b'\\''c'");
        assert!(needs_auth("Failed to set time zone: Interactive authentication required."));
    }
}

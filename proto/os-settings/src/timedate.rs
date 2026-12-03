//! Date and time through systemd-timedated (`timedatectl`). Changing the time zone or NTP is a
//! privileged call that polkit authorizes: administrators pass without a prompt
//! (/etc/polkit-1/rules.d/50-os-wheel.rules, like sudo), anyone else gets the session's polkit agent
//! (hyprpolkitagent) asking for a password, which is why a change may wait for the user.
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

pub fn set_zone(zone: &str) -> Result<(), CmdErr> {
    change(&["set-timezone", zone])
}

pub fn set_ntp(on: bool) -> Result<(), CmdErr> {
    change(&["set-ntp", if on { "true" } else { "false" }])
}

/// Runs a change; polkit decides (the agent's password dialog may take a while, hence the long wait).
fn change(args: &[&str]) -> Result<(), CmdErr> {
    run_for("timedatectl", args, 120).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show() {
        let t = parse_show("Timezone=Europe/Istanbul\nLocalRTC=no\nCanNTP=yes\nNTP=yes\nNTPSynchronized=no\n");
        assert_eq!(t, TimeInfo { zone: "Europe/Istanbul".into(), ntp: true, can_ntp: true, synced: false });
    }
}

//! The firewall (ufw, driven by the root helper os-firewall): nothing comes in except what it lists.
//! Its state is mirrored to a world-readable file, so reading needs no root; turning remote login
//! (SSH) on or off goes through pkexec (polkit action org.os.firewall: administrators pass without a
//! prompt, anyone else gets the polkit agent).
use crate::sys::{run_for, CmdErr};

pub const STATE: &str = "/var/lib/os/firewall";
fn helper() -> String {
    crate::prefix::helper("os-firewall")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Firewall {
    pub enabled: bool,
    /// Port 22 is open (remote login).
    pub ssh: bool,
}

/// None: the firewall was never set up (no state file).
pub fn load() -> Option<Firewall> {
    std::fs::read_to_string(STATE).ok().and_then(|t| parse(&t))
}

/// `enabled=1 ssh=0`.
pub fn parse(line: &str) -> Option<Firewall> {
    let field = |k: &str| line.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('='));
    Some(Firewall { enabled: field("enabled")? == "1", ssh: field("ssh")? == "1" })
}

pub fn set_ssh(on: bool) -> Result<(), CmdErr> {
    run_for("pkexec", &[helper().as_str(), "ssh", if on { "on" } else { "off" }], 120).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_line() {
        assert_eq!(parse("enabled=1 ssh=0\n"), Some(Firewall { enabled: true, ssh: false }));
        assert_eq!(parse("garbage"), None);
    }
}

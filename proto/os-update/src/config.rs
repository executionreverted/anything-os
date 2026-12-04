//! Settings: /etc/os/update.conf (where releases come from; part of the image) and
//! ~/.config/os/update.conf (the user's channel, daily check, when to install). Both are `key=value`
//! lines; unknown keys are ignored.
use crate::manifest::Channel;
use crate::store::Layout;
use crate::util::{config_dir, write_atomic, Res};
use std::fs;
use std::path::PathBuf;

pub fn parse_kv(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string())))
        .collect()
}

fn get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// `owner/name` on GitHub.
    pub repo: String,
    /// The API root (https://api.github.com; a loopback http URL for local tests).
    pub api: String,
}

impl Source {
    pub fn load(l: &Layout) -> Res<Source> {
        let text = fs::read_to_string(l.path("/etc/os/update.conf")).map_err(|_| "no /etc/os/update.conf: updates are not configured on this image".to_string())?;
        let kv = parse_kv(&text);
        let repo = get(&kv, "repo").filter(|r| r.split('/').count() == 2 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))).ok_or("update.conf: bad repo")?;
        Ok(Source { repo: repo.to_string(), api: get(&kv, "api").unwrap_or("https://api.github.com").trim_end_matches('/').to_string() })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Now,
    Restart,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub channel: Channel,
    pub auto_check: bool,
    pub install: When,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { channel: Channel::Stable, auto_check: true, install: When::Restart }
    }
}

impl Prefs {
    pub fn path() -> PathBuf {
        config_dir().join("update.conf")
    }

    pub fn parse(text: &str) -> Prefs {
        let kv = parse_kv(text);
        let d = Prefs::default();
        Prefs {
            channel: get(&kv, "channel").and_then(Channel::parse).unwrap_or(d.channel),
            auto_check: get(&kv, "auto_check").map_or(d.auto_check, |v| v != "0" && v != "false"),
            install: match get(&kv, "install") {
                Some("now") => When::Now,
                Some("restart") => When::Restart,
                _ => d.install,
            },
        }
    }

    pub fn load() -> Prefs {
        fs::read_to_string(Self::path()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> Res<()> {
        let text = format!(
            "# os-update preferences (Settings > Updates)\nchannel={}\nauto_check={}\ninstall={}\n",
            self.channel.name(),
            if self.auto_check { 1 } else { 0 },
            match self.install {
                When::Now => "now",
                When::Restart => "restart",
            }
        );
        write_atomic(&Self::path(), text.as_bytes(), 0o644)
    }

    /// `channel=beta`, `auto_check=0`, `install=now` (what `os-update set` takes).
    pub fn set(&mut self, kv: &str) -> Res<()> {
        let (k, v) = kv.split_once('=').ok_or("expected key=value")?;
        match (k, v) {
            ("channel", c) => self.channel = Channel::parse(c).ok_or("channel is stable or beta")?,
            ("auto_check", "1" | "true") => self.auto_check = true,
            ("auto_check", "0" | "false") => self.auto_check = false,
            ("install", "now") => self.install = When::Now,
            ("install", "restart") => self.install = When::Restart,
            _ => return Err(format!("unknown setting {kv}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip() {
        let p = Prefs::parse("# x\nchannel = beta\nauto_check=0\ninstall=now\nbogus=1\n");
        assert_eq!(p, Prefs { channel: Channel::Beta, auto_check: false, install: When::Now });
        assert_eq!(Prefs::parse("channel=nightly"), Prefs::default());
        let mut q = Prefs::default();
        q.set("channel=beta").unwrap();
        q.set("install=now").unwrap();
        assert!(q.set("channel=nightly").is_err() && q.set("x").is_err());
        assert_eq!(q.channel, Channel::Beta);
    }
}

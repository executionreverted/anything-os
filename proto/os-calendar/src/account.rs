//! The connected CalDAV accounts: `~/.config/os/calendar/accounts.json` (Settings writes it) and the
//! vdirsyncer and khal configs made from it. No password is ever in either file: vdirsyncer asks
//! `os-calendar-sync password <account>` for it each time it connects ([`crate::secret`]).
//!
//! accounts.json:
//! ```json
//! {"accounts": [{"id": "icloud", "provider": "icloud", "url": "https://caldav.icloud.com/",
//!                "username": "me@icloud.com", "secret": "keyring"}],
//!  "default": "icloud/home", "hidden": ["icloud/birthdays"]}
//! ```
use crate::Paths;
use serde_json::{json, Value};

/// The services the Connect sheet offers. Google is not a CalDAV preset: its two-way access needs an
/// OAuth client of the user's own, so Settings offers its read-only secret address instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    ICloud,
    Fastmail,
    Nextcloud,
    CalDav,
}

pub const PROVIDERS: [Provider; 4] = [Provider::ICloud, Provider::Fastmail, Provider::Nextcloud, Provider::CalDav];

impl Provider {
    pub fn key(self) -> &'static str {
        match self {
            Provider::ICloud => "icloud",
            Provider::Fastmail => "fastmail",
            Provider::Nextcloud => "nextcloud",
            Provider::CalDav => "caldav",
        }
    }

    pub fn from_key(k: &str) -> Option<Provider> {
        PROVIDERS.into_iter().find(|p| p.key() == k)
    }

    /// The name shown for it.
    pub fn name(self) -> &'static str {
        match self {
            Provider::ICloud => "iCloud",
            Provider::Fastmail => "Fastmail",
            Provider::Nextcloud => "Nextcloud",
            Provider::CalDav => "CalDAV",
        }
    }

    /// The server it always uses; None: the user gives it.
    pub fn fixed_url(self) -> Option<&'static str> {
        match self {
            Provider::ICloud => Some("https://caldav.icloud.com/"),
            Provider::Fastmail => Some("https://caldav.fastmail.com/dav/calendars/"),
            Provider::Nextcloud | Provider::CalDav => None,
        }
    }

    /// The server URL to use for what the user typed (Nextcloud and ownCloud: the server's address is
    /// enough, its DAV path is added).
    pub fn server_url(self, typed: &str) -> Result<String, String> {
        if let Some(u) = self.fixed_url() {
            return Ok(u.to_string());
        }
        let mut u = typed.trim().to_string();
        if u.is_empty() {
            return Err("the server address is missing".into());
        }
        if !u.contains("://") {
            u = format!("https://{u}");
        }
        if !(u.starts_with("https://") || u.starts_with("http://")) || u.chars().any(|c| c.is_whitespace() || c == '"' || c.is_control()) {
            return Err("the server address must be an https:// address".into());
        }
        if self == Provider::Nextcloud && !u.contains("/remote.php/") {
            u = format!("{}/remote.php/dav/", u.trim_end_matches('/'));
        }
        Ok(u)
    }
}

/// Where an account's password is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretStore {
    /// The Secret Service (the session keyring), through secret-tool.
    Keyring,
    /// A 0600 file under ~/.local/share/os/calendar/secrets/ (no keyring answered).
    File,
}

impl SecretStore {
    pub fn key(self) -> &'static str {
        match self {
            SecretStore::Keyring => "keyring",
            SecretStore::File => "file",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    /// Short and file-name safe: names the vdirsyncer pair and the account's folder.
    pub id: String,
    pub provider: Provider,
    pub url: String,
    pub username: String,
    pub secret: SecretStore,
}

impl Account {
    /// "iCloud · me@icloud.com".
    pub fn label(&self) -> String {
        format!("{} · {}", self.provider.name(), self.username)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub accounts: Vec<Account>,
    /// "account/calendar" new events go to; None: the first synced calendar.
    pub default: Option<String>,
    /// "account/calendar" ids not shown in the calendar.
    pub hidden: Vec<String>,
}

/// An id is lowercase letters, digits, `-` and `_` (it is a folder and a vdirsyncer section name).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') && !id.starts_with('-')
}

impl Config {
    pub fn load(p: &Paths) -> Config {
        let Some(v) = std::fs::read_to_string(p.accounts()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Config::default() };
        let accounts = v["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let id = a["id"].as_str().filter(|id| valid_id(id))?.to_string();
                Some(Account {
                    id,
                    provider: Provider::from_key(a["provider"].as_str()?)?,
                    url: a["url"].as_str()?.to_string(),
                    username: a["username"].as_str().unwrap_or("").to_string(),
                    secret: if a["secret"] == "file" { SecretStore::File } else { SecretStore::Keyring },
                })
            })
            .collect();
        let strings = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
        Config { accounts, default: v["default"].as_str().map(str::to_string), hidden: strings("hidden") }
    }

    pub fn to_json(&self) -> Value {
        let accounts: Vec<Value> =
            self.accounts.iter().map(|a| json!({ "id": a.id, "provider": a.provider.key(), "url": a.url, "username": a.username, "secret": a.secret.key() })).collect();
        json!({ "accounts": accounts, "default": self.default, "hidden": self.hidden })
    }

    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// A free id for a new account of `provider` ("icloud", "icloud-2", ...).
    pub fn new_id(&self, provider: Provider) -> String {
        let base = provider.key();
        (1..)
            .map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") })
            .find(|id| self.account(id).is_none())
            .unwrap_or_else(|| base.to_string())
    }

    /// Saves accounts.json and writes the vdirsyncer and khal configs from it (all in one go, so they
    /// never disagree).
    pub fn save(&self, p: &Paths) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(|e| e.to_string())?;
        crate::write_atomic(&p.accounts(), text.as_bytes())?;
        crate::write_atomic(&p.vdirsyncer_conf(), vdirsyncer_conf(p, self, &crate::helper()).as_bytes())?;
        crate::write_atomic(&p.khal_conf(), khal_conf(p, self).as_bytes())
    }
}

/// A value in vdirsyncer's config: JSON.
fn q(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// vdirsyncer's config for the accounts: one pair per account, the server as storage a and the local
/// vdir as b; the server wins a conflict (the sync helper keeps the local copy first). `helper` is the
/// program vdirsyncer runs to fetch the password.
pub fn vdirsyncer_conf(p: &Paths, cfg: &Config, helper: &str) -> String {
    let mut out = String::from("# Written by the OS from accounts.json (Settings > Calendar). Changes here are replaced.\n# Passwords are not in this file: vdirsyncer fetches each one from the keyring when it connects.\n\n");
    out.push_str(&format!("[general]\nstatus_path = {}\n", q(&format!("{}/", p.vdirsyncer_status().display()))));
    for a in &cfg.accounts {
        let local = format!("{}/", p.account_dir(&a.id).display());
        // A file:// "server" is a folder (the sync's tests; Settings only makes https accounts).
        let remote = match a.url.strip_prefix("file://") {
            Some(dir) => format!("type = \"filesystem\"\npath = {}\nfileext = \".ics\"\n", q(dir)),
            None => format!("type = \"caldav\"\nurl = {}\nusername = {}\npassword.fetch = [\"command\", {}, \"password\", {}]\n", q(&a.url), q(&a.username), q(helper), q(&a.id)),
        };
        out.push_str(&format!(
            "\n[pair {id}]\na = {remote_name}\nb = {local_name}\ncollections = [\"from a\"]\nconflict_resolution = \"a wins\"\nmetadata = [\"displayname\", \"color\"]\n\n\
             [storage {id}_remote]\n{remote}\n[storage {id}_local]\ntype = \"filesystem\"\npath = {path}\nfileext = \".ics\"\n",
            id = a.id,
            remote_name = q(&format!("{}_remote", a.id)),
            local_name = q(&format!("{}_local", a.id)),
            path = q(&local),
        ));
    }
    out
}

/// A khal config over the same vdirs (`khal -c ~/.config/os/calendar/khal.conf`), so the synced
/// calendars can be read and edited in a terminal too.
pub fn khal_conf(p: &Paths, cfg: &Config) -> String {
    let mut out = String::from("# Written by the OS from accounts.json (Settings > Calendar). Use: khal -c ~/.config/os/calendar/khal.conf\n\n[calendars]\n");
    for a in &cfg.accounts {
        out.push_str(&format!("\n[[os_{}]]\npath = {}/*\ntype = discover\n", a.id.replace('-', "_"), p.account_dir(&a.id).display()));
    }
    if let Some(d) = &cfg.default {
        if let Some((acct, coll)) = d.split_once('/') {
            out.push_str(&format!("\n[default]\ndefault_calendar = {}\n", if crate::vdir::valid_name(coll) && valid_id(acct) { coll } else { "" }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn cfg() -> Config {
        Config {
            accounts: vec![
                Account { id: "icloud".into(), provider: Provider::ICloud, url: "https://caldav.icloud.com/".into(), username: "me@icloud.com".into(), secret: SecretStore::Keyring },
                Account { id: "caldav".into(), provider: Provider::CalDav, url: "https://dav.example.org/cal/\"x".into(), username: "a\"b".into(), secret: SecretStore::File },
            ],
            default: Some("icloud/home".into()),
            hidden: vec!["icloud/birthdays".into()],
        }
    }

    #[test]
    fn the_vdirsyncer_config_names_no_password() {
        let p = Paths::new(Path::new("/home/u"));
        let text = vdirsyncer_conf(&p, &cfg(), "/usr/lib/os/bin/os-calendar-sync");
        assert!(text.contains("[pair icloud]\na = \"icloud_remote\"\nb = \"icloud_local\"\ncollections = [\"from a\"]\nconflict_resolution = \"a wins\""), "{text}");
        assert!(text.contains("status_path = \"/home/u/.local/state/os/calendar/vdirsyncer/\""));
        assert!(text.contains("password.fetch = [\"command\", \"/usr/lib/os/bin/os-calendar-sync\", \"password\", \"icloud\"]"));
        assert!(text.contains("path = \"/home/u/.local/share/os/calendars/icloud/\"\nfileext = \".ics\""));
        // Quotes in what the user typed cannot break out of the value.
        assert!(text.contains("username = \"a\\\"b\"") && text.contains("url = \"https://dav.example.org/cal/\\\"x\""));
        for line in text.lines() {
            let key = line.split('=').next().unwrap_or("").trim();
            assert!(key != "password", "no plain password key: {line}");
        }
        assert!(!text.contains("secret"), "the keyring choice is not in the config");
    }

    #[test]
    fn accounts_round_trip_and_ids() {
        let home = std::env::temp_dir().join(format!("os-calendar-acct-{}", std::process::id()));
        let p = Paths::new(&home);
        let c = cfg();
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p), c);
        assert!(std::fs::read_to_string(p.vdirsyncer_conf()).unwrap().contains("[pair caldav]"));
        assert!(std::fs::read_to_string(p.khal_conf()).unwrap().contains("[[os_icloud]]\npath = "));
        assert_eq!(c.new_id(Provider::ICloud), "icloud-2");
        assert_eq!(c.new_id(Provider::Fastmail), "fastmail");
        assert!(valid_id("icloud-2") && !valid_id("../x") && !valid_id("") && !valid_id("A"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn server_urls() {
        assert_eq!(Provider::ICloud.server_url("ignored").unwrap(), "https://caldav.icloud.com/");
        assert_eq!(Provider::Nextcloud.server_url("cloud.example.org").unwrap(), "https://cloud.example.org/remote.php/dav/");
        assert_eq!(Provider::Nextcloud.server_url("https://x.org/remote.php/dav/").unwrap(), "https://x.org/remote.php/dav/");
        assert_eq!(Provider::CalDav.server_url("https://dav.x.org/cal").unwrap(), "https://dav.x.org/cal");
        assert!(Provider::CalDav.server_url("").is_err());
        assert!(Provider::CalDav.server_url("ftp://x").is_err());
        assert!(Provider::CalDav.server_url("https://a b").is_err());
    }
}

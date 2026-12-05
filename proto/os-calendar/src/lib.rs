//! os-calendar: the user's calendars as plain files, shared by the shell, Settings and the agent's tools.
//!
//! Two-way sync: each connected CalDAV account is a vdirsyncer pair between the server and a local vdir
//! (one folder per calendar, one `.ics` file per event, the layout khal reads). The OS writes its own
//! vdirsyncer config from the accounts list; the user's own ~/.config/vdirsyncer is never touched.
//!
//! Where things are (all under the user's home, nothing leaves the machine but vdirsyncer's requests):
//! - `~/.config/os/calendar/accounts.json`: the accounts (no passwords), the default calendar for new
//!   events and the hidden calendars ([`account`]);
//! - `~/.config/os/calendar/vdirsyncer.conf` and `khal.conf`: written from it, never edited by hand;
//! - `~/.local/share/os/calendars/<account>/<calendar>/*.ics`: the synced events ([`vdir`]);
//! - `~/.local/share/os/calendar/secrets/<account>`: a password, only when no keyring answers ([`secret`]);
//! - `~/.local/share/os/calendar/conflicts/<account>/`: local changes the server overrode ([`sync`]);
//! - `~/.local/state/os/calendar/`: vdirsyncer's status, the sync lock and the last-sync manifests;
//! - `~/.local/state/os/calendar-sync.json` and `.log`: the last sync's outcome ([`status`]) and its log.
//!
//! Other read-only sources the clock's dropdown has always shown (an .ics file, khal's own calendars,
//! calcurse, an .ics URL's cache) are read by [`sources`].
pub mod account;
pub mod ics;
pub mod secret;
pub mod sources;
pub mod status;
pub mod sync;
pub mod vdir;

#[path = "../../prefix.rs"]
mod prefix;

use std::path::{Path, PathBuf};

pub use ics::{Event, Origin, Time};

/// The user's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// The sync helper: `<prefix>/lib/os/bin/os-calendar-sync`.
pub fn helper() -> String {
    prefix::helper("os-calendar-sync")
}

/// Where each file lives for a home.
#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
}

impl Paths {
    pub fn new(home: &Path) -> Self {
        Self { home: home.to_path_buf() }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.home.join(".config/os/calendar")
    }
    pub fn accounts(&self) -> PathBuf {
        self.config_dir().join("accounts.json")
    }
    pub fn vdirsyncer_conf(&self) -> PathBuf {
        self.config_dir().join("vdirsyncer.conf")
    }
    pub fn khal_conf(&self) -> PathBuf {
        self.config_dir().join("khal.conf")
    }
    /// The synced calendars: `<account>/<calendar>/`.
    pub fn calendars(&self) -> PathBuf {
        self.home.join(".local/share/os/calendars")
    }
    pub fn account_dir(&self, account: &str) -> PathBuf {
        self.calendars().join(account)
    }
    pub fn secrets(&self) -> PathBuf {
        self.home.join(".local/share/os/calendar/secrets")
    }
    pub fn conflicts(&self) -> PathBuf {
        self.home.join(".local/share/os/calendar/conflicts")
    }
    pub fn state(&self) -> PathBuf {
        self.home.join(".local/state/os/calendar")
    }
    /// vdirsyncer's own status folder.
    pub fn vdirsyncer_status(&self) -> PathBuf {
        self.state().join("vdirsyncer")
    }
    pub fn status(&self) -> PathBuf {
        self.home.join(".local/state/os/calendar-sync.json")
    }
    pub fn log(&self) -> PathBuf {
        self.home.join(".local/state/os/calendar-sync.log")
    }
}

/// Writes `bytes` to `path` through a temporary file beside it (not `.ics`, so a sync running at the same
/// moment never reads half a file), creating the folder.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Seconds since 1970.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

//! The sidebar's places: XDG user folders, the OS folders, recent files, the trash and drives
//! (`lsblk`; an unmounted removable drive mounts through `udisksctl` when it is installed).
use crate::fsops::{self, Entry};
use os_ui::icons::Icon;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the main view shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Location {
    Dir(PathBuf),
    Recent,
    Trash,
}

#[derive(Clone, Debug)]
pub struct Place {
    /// The i18n key of its name.
    pub key: &'static str,
    pub icon: Icon,
    pub location: Location,
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub label: String,
    pub device: String,
    pub size: String,
    pub mount: Option<PathBuf>,
    pub removable: bool,
}

/// `XDG_<NAME>_DIR` from ~/.config/user-dirs.dirs, or `fallback` under $HOME.
fn user_dir(name: &str, fallback: &str) -> PathBuf {
    let home = fsops::home();
    let file = home.join(".config/user-dirs.dirs");
    let key = format!("XDG_{name}_DIR=");
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| {
            text.lines().find_map(|l| {
                let v = l.trim().strip_prefix(&key)?.trim_matches('"');
                Some(match v.strip_prefix("$HOME") {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(v),
                })
            })
        })
        .unwrap_or_else(|| home.join(fallback))
}

pub fn places() -> Vec<Place> {
    let home = fsops::home();
    let dir = |key: &'static str, icon, p: PathBuf| Place { key, icon, location: Location::Dir(p) };
    let mut out = vec![dir("home", Icon::Home, home.clone())];
    for (key, icon, xdg, fallback) in [
        ("desktop", Icon::Desktop, "DESKTOP", "Desktop"),
        ("documents", Icon::FileText, "DOCUMENTS", "Documents"),
        ("downloads", Icon::Download, "DOWNLOAD", "Downloads"),
        ("pictures", Icon::Image, "PICTURES", "Pictures"),
        ("videos", Icon::Film, "VIDEOS", "Videos"),
        ("music", Icon::Music, "MUSIC", "Music"),
    ] {
        let p = user_dir(xdg, fallback);
        if p.is_dir() && p != home {
            out.push(dir(key, icon, p));
        }
    }
    let artifacts = home.join("artifacts");
    if artifacts.is_dir() {
        out.push(dir("artifacts", Icon::Sparkles, artifacts));
    }
    out.push(Place { key: "recent", icon: Icon::Clock, location: Location::Recent });
    out.push(Place { key: "trash", icon: Icon::Trash, location: Location::Trash });
    out.push(dir("root", Icon::HardDrive, PathBuf::from("/")));
    out
}

/// Partitions worth showing: mounted outside the system tree, or removable/hotplug ones.
pub fn drives() -> Vec<Drive> {
    let Ok(out) = Command::new("lsblk")
        .args(["-J", "-o", "NAME,PATH,LABEL,SIZE,TYPE,FSTYPE,MOUNTPOINT,RM,HOTPLUG"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else { return Vec::new() };
    let mut drives = Vec::new();
    fn walk(node: &serde_json::Value, inherit_removable: bool, out: &mut Vec<Drive>) {
        let s = |k: &str| node[k].as_str().unwrap_or("").to_string();
        let removable = inherit_removable || node["rm"].as_bool().unwrap_or(false) || node["hotplug"].as_bool().unwrap_or(false);
        let mount = node["mountpoint"].as_str().map(PathBuf::from);
        let system = mount.as_deref().map_or(false, |m| {
            m == Path::new("/") || m.starts_with("/boot") || m.starts_with("/efi") || m == Path::new("/home") || m.starts_with("/var") || m == Path::new("[SWAP]")
        });
        let has_fs = !s("fstype").is_empty() && s("fstype") != "swap";
        if has_fs && !system && (mount.is_some() || removable) && matches!(s("type").as_str(), "part" | "disk" | "rom" | "crypt") {
            let label = if s("label").is_empty() { s("name") } else { s("label") };
            out.push(Drive { label, device: s("path"), size: s("size"), mount, removable });
        }
        if let Some(children) = node["children"].as_array() {
            for c in children {
                walk(c, removable, out);
            }
        }
    }
    for d in v["blockdevices"].as_array().into_iter().flatten() {
        walk(d, false, &mut drives);
    }
    drives
}

/// Mounts a drive with udisksctl; returns its mount point.
pub fn mount(device: &str) -> Result<PathBuf, String> {
    if !fsops::have("udisksctl") {
        return Err(crate::i18n::t("no_udisks").into());
    }
    let out = Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", device]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "Mounted /dev/sdb1 at /run/media/user/LABEL"
    match text.split(" at ").nth(1) {
        Some(p) if out.status.success() => Ok(PathBuf::from(p.trim().trim_end_matches('.'))),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

/// Recently used files from ~/.local/share/recently-used.xbel (written by GTK apps), newest first.
pub fn recent() -> Vec<Entry> {
    let file = fsops::home().join(".local/share/recently-used.xbel");
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let mut items: Vec<(String, PathBuf)> = text
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let attr = |name: &str| b.split(&format!("{name}=\"")).nth(1)?.split('"').next().map(str::to_string);
            let href = attr("href")?;
            let path = fsops::uri_decode(href.strip_prefix("file://")?);
            let when = attr("visited").or_else(|| attr("modified")).unwrap_or_default();
            Some((when, path))
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|(_, p)| seen.insert(p.clone()))
        .filter_map(|(_, p)| {
            let mut e = fsops::entry_of(&p)?;
            e.note = p.parent().map(fsops::display_path);
            Some(e)
        })
        .take(200)
        .collect()
}

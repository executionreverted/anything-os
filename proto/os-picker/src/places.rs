//! The places column: the XDG user folders (as os-files lists them), the mounted drives
//! (/proc/self/mounts: removable media and other disks, no system mounts), the file system root and
//! the folders picked from lately.
use crate::fsops;
use crate::i18n::t;
use os_ui::icons::Icon;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Places,
    Drives,
    Recent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub icon: Icon,
    pub path: PathBuf,
    pub group: Group,
}

/// `XDG_<NAME>_DIR` from ~/.config/user-dirs.dirs, or `fallback` under home.
fn user_dir(home: &Path, name: &str, fallback: &str) -> PathBuf {
    let key = format!("XDG_{name}_DIR=");
    std::fs::read_to_string(home.join(".config/user-dirs.dirs"))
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

/// The mount table's octal escapes (`\040` for a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push(((b[i + 1] - b'0') as u32 * 64 + (b[i + 2] - b'0') as u32 * 8 + (b[i + 3] - b'0') as u32) as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Drives worth offering from a mount table: what is mounted under /run/media, /media or /mnt (the
/// places removable media and other disks go), each once.
pub fn drives_from(mounts: &str) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(_dev), Some(point), Some(fstype)) = (f.next(), f.next(), f.next()) else { continue };
        let point = unescape(point);
        let removable = point.starts_with("/run/media/") || point.starts_with("/media/");
        if !(removable || point.starts_with("/mnt/")) || matches!(fstype, "autofs" | "tmpfs" | "proc" | "sysfs" | "cgroup2" | "fuse.portal") {
            continue;
        }
        let path = PathBuf::from(&point);
        if out.iter().any(|p| p.path == path) {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| point.clone());
        out.push(Place { name, icon: if removable { Icon::Usb } else { Icon::HardDrive }, path, group: Group::Drives });
    }
    out
}

/// The whole column: user folders that exist, drives, the root, then the recent folders that still
/// exist and are not listed above.
pub fn places(home: &Path, recent: &[PathBuf]) -> Vec<Place> {
    let place = |name: &str, icon, path: PathBuf| Place { name: name.to_string(), icon, path, group: Group::Places };
    let mut out = vec![place(t("home"), Icon::Home, home.to_path_buf())];
    for (key, icon, xdg, fallback) in [
        ("desktop", Icon::Desktop, "DESKTOP", "Desktop"),
        ("documents", Icon::FileText, "DOCUMENTS", "Documents"),
        ("downloads", Icon::Download, "DOWNLOAD", "Downloads"),
        ("pictures", Icon::Image, "PICTURES", "Pictures"),
        ("videos", Icon::Film, "VIDEOS", "Videos"),
        ("music", Icon::Music, "MUSIC", "Music"),
    ] {
        let p = user_dir(home, xdg, fallback);
        if p.is_dir() && p != home {
            out.push(place(t(key), icon, p));
        }
    }
    out.extend(drives_from(&std::fs::read_to_string("/proc/self/mounts").unwrap_or_default()));
    out.push(place(t("root"), Icon::HardDrive, PathBuf::from("/")));
    for p in recent.iter().filter(|p| p.is_dir()) {
        if !out.iter().any(|o| o.path == *p) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| fsops::display_path(p));
            out.push(Place { name, icon: Icon::Clock, path: p.clone(), group: Group::Recent });
        }
    }
    out
}

/// Where a new picker opens without a remembered folder: the user folder that fits the first filter
/// (videos, music, pictures), else home.
pub fn default_start(home: &Path, filter: Option<&crate::model::Filter>) -> PathBuf {
    let pick = |xdg: &str, fallback: &str| Some(user_dir(home, xdg, fallback)).filter(|p| p.is_dir());
    let by_kind = filter.and_then(|f| {
        if f.mimes.iter().any(|m| m.starts_with("video/")) {
            pick("VIDEOS", "Videos")
        } else if f.mimes.iter().any(|m| m.starts_with("audio/")) {
            pick("MUSIC", "Music")
        } else if f.mimes.iter().any(|m| m.starts_with("image/")) {
            pick("PICTURES", "Pictures")
        } else {
            None
        }
    });
    by_kind.unwrap_or_else(|| home.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_come_from_the_media_folders() {
        let table = "\
/dev/nvme0n1p2 / btrfs rw,relatime 0 0
/dev/nvme0n1p1 /boot/efi vfat rw 0 0
/dev/sda1 /run/media/cnr/My\\040Disk exfat rw 0 0
/dev/sdb1 /mnt/archive ext4 rw 0 0
/dev/sdb1 /mnt/archive ext4 rw 0 0
tmpfs /run/user/1000 tmpfs rw 0 0
systemd-1 /mnt/auto autofs rw 0 0";
        let d = drives_from(table);
        assert_eq!(d.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["My Disk", "archive"]);
        assert_eq!(d[0].path, PathBuf::from("/run/media/cnr/My Disk"));
        assert_eq!((d[0].icon, d[1].icon), (Icon::Usb, Icon::HardDrive));
        assert!(d.iter().all(|p| p.group == Group::Drives));
    }

    #[test]
    fn user_folders_and_recent_ones() {
        let home = std::env::temp_dir().join(format!("os-picker-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in ["Videos", "Music", ".config", "Work/clips"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".config/user-dirs.dirs"), "XDG_MUSIC_DIR=\"$HOME/Music\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n").unwrap();
        let recent = [home.join("Work/clips"), home.join("Videos"), home.join("gone")];
        let p = places(&home, &recent);
        let names: Vec<&str> = p.iter().filter(|p| p.group != Group::Drives).map(|p| p.name.as_str()).collect();
        assert_eq!(names, [t("home"), t("videos"), t("music"), t("root"), "clips"], "desktop is home here; listed and gone folders are not repeated");
        assert_eq!(p.last().unwrap().group, Group::Recent);
        assert_eq!(default_start(&home, Some(&crate::model::Filter::videos())), home.join("Videos"));
        assert_eq!(default_start(&home, Some(&crate::model::Filter::images())), home.clone(), "no Pictures folder here");
        assert_eq!(default_start(&home, None), home.clone());
        std::fs::remove_dir_all(&home).unwrap();
    }
}

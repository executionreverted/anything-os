//! Default applications through xdg-mime (~/.config/mimeapps.list over /etc/xdg/mimeapps.list).
//! Each kind sets every MIME type of its group at once; candidates are the installed .desktop
//! entries that declare one of those types.
use crate::sys::{home_dir, run, CmdErr};
use std::path::PathBuf;

/// (id, MIME types). The first type is the one asked for the current default.
pub const KINDS: [(&str, &[&str]); 7] = [
    ("browser", &["x-scheme-handler/https", "x-scheme-handler/http", "text/html", "application/xhtml+xml"]),
    ("image", &["image/png", "image/jpeg", "image/gif", "image/webp", "image/avif", "image/heif", "image/jxl", "image/bmp", "image/tiff", "image/svg+xml"]),
    ("video", &["video/mp4", "video/webm", "video/x-matroska", "video/quicktime", "video/x-msvideo", "video/mpeg", "video/ogg"]),
    ("audio", &["audio/mpeg", "audio/flac", "audio/ogg", "audio/opus", "audio/x-wav", "audio/wav", "audio/mp4", "audio/aac", "audio/webm"]),
    ("pdf", &["application/pdf"]),
    ("text", &["text/plain", "text/markdown", "text/csv", "text/x-log", "application/json", "application/x-shellscript", "application/toml", "application/yaml", "application/xml"]),
    ("folder", &["inode/directory"]),
];

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// Desktop file id ("firefox.desktop").
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub id: &'static str,
    /// Desktop id of the current default ("" = none).
    pub current: String,
    pub apps: Vec<App>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub name: String,
    pub mimes: Vec<String>,
    pub hidden: bool,
}

/// The [Desktop Entry] group of a .desktop file: Name, MimeType, Hidden.
pub fn parse_entry(text: &str) -> Entry {
    let mut e = Entry::default();
    let mut in_main = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_main = l == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        match l.split_once('=') {
            Some(("Name", v)) => e.name = v.trim().to_string(),
            Some(("MimeType", v)) => e.mimes = v.split(';').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect(),
            Some(("Hidden", v)) => e.hidden = v.trim() == "true",
            _ => {}
        }
    }
    e
}

fn app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![home_dir().join(".local/share/applications")];
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&data).map(|d| d.join("applications")));
    dirs
}

/// Installed entries; a desktop id found twice keeps the first (user dirs win).
fn entries() -> Vec<(String, Entry)> {
    let mut out: Vec<(String, Entry)> = Vec::new();
    for dir in app_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).collect();
        files.sort();
        for p in files {
            let id = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if out.iter().any(|(i, _)| *i == id) {
                continue;
            }
            if let Ok(t) = std::fs::read_to_string(&p) {
                out.push((id, parse_entry(&t)));
            }
        }
    }
    out
}

pub fn load() -> Result<Vec<Kind>, CmdErr> {
    let all = entries();
    let mut kinds = Vec::new();
    for (id, mimes) in KINDS {
        let current = run("xdg-mime", &["query", "default", mimes[0]])?.trim().to_string();
        let mut apps: Vec<App> = all
            .iter()
            .filter(|(d, e)| !e.hidden && (e.mimes.iter().any(|m| mimes.contains(&m.as_str())) || *d == current))
            .map(|(d, e)| App { id: d.clone(), name: if e.name.is_empty() { d.trim_end_matches(".desktop").to_string() } else { e.name.clone() } })
            .collect();
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        kinds.push(Kind { id, current, apps });
    }
    Ok(kinds)
}

/// Makes `app` the default for every type of the kind.
pub fn set(kind: &str, app: &str) -> Result<(), CmdErr> {
    let Some((_, mimes)) = KINDS.iter().find(|(k, _)| *k == kind) else { return Err(CmdErr::Failed(format!("{kind}: unknown kind"))) };
    let mut args = vec!["default", app];
    args.extend(mimes.iter());
    run("xdg-mime", &args).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry() {
        let t = "[Desktop Entry]\nName=imv\nName[tr]=imv\nMimeType=image/png;image/jpeg;\nHidden=false\n[Desktop Action new]\nName=New\n";
        let e = parse_entry(t);
        assert_eq!(e.name, "imv");
        assert_eq!(e.mimes, vec!["image/png", "image/jpeg"]);
        assert!(!e.hidden);
    }
}

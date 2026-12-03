//! "Open with": applications from the .desktop files that declare the file's MIME type, the
//! default one (xdg-mime) first. Launching goes through `gio launch`, which honours Exec field codes.
use crate::fsops;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct App {
    /// The desktop file id, e.g. `mpv.desktop`.
    pub id: String,
    pub name: String,
    pub file: PathBuf,
    mimes: Vec<String>,
}

fn dirs() -> Vec<PathBuf> {
    let home = fsops::home();
    let mut v = vec![home.join(".local/share/applications"), PathBuf::from("/usr/local/share/applications"), PathBuf::from("/usr/share/applications")];
    if let Some(extra) = std::env::var_os("XDG_DATA_DIRS") {
        for d in std::env::split_paths(&extra) {
            let p = d.join("applications");
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    v
}

fn parse(file: &Path) -> Option<App> {
    let text = std::fs::read_to_string(file).ok()?;
    let local_key = (crate::i18n::lang() == crate::i18n::Lang::Tr).then_some("Name[tr]=");
    let (mut name, mut local, mut mimes, mut in_entry) = (None, None, Vec::new(), false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(v) = line.strip_prefix("Name=") {
            name = Some(v.to_string());
        } else if let Some(v) = local_key.and_then(|k| line.strip_prefix(k)) {
            local = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("MimeType=") {
            mimes = v.split(';').filter(|s| !s.is_empty()).map(str::to_string).collect();
        } else if line == "NoDisplay=true" || line == "Hidden=true" {
            return None;
        }
    }
    Some(App { id: file.file_name()?.to_string_lossy().into_owned(), name: local.or(name)?, file: file.to_path_buf(), mimes })
}

/// Applications that open `mime` (a `type/*` wildcard counts), the default first.
pub fn for_mime(mime: &str) -> Vec<App> {
    let wildcard = format!("{}/*", mime.split('/').next().unwrap_or(""));
    let mut seen = std::collections::HashSet::new();
    let mut apps: Vec<App> = dirs()
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.path().extension().map_or(false, |x| x == "desktop"))
        .filter_map(|e| parse(&e.path()))
        .filter(|a| a.mimes.iter().any(|m| m == mime || *m == wildcard))
        .filter(|a| seen.insert(a.id.clone()))
        .collect();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    if let Some(def) = default_for(mime) {
        if let Some(i) = apps.iter().position(|a| a.id == def) {
            let a = apps.remove(i);
            apps.insert(0, a);
        }
    }
    apps
}

pub fn default_for(mime: &str) -> Option<String> {
    let out = Command::new("xdg-mime").args(["query", "default", mime]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!id.is_empty()).then_some(id)
}

/// The default application's display name for `mime`.
pub fn default_name(mime: &str) -> Option<String> {
    let id = default_for(mime)?;
    dirs().iter().map(|d| d.join(&id)).find(|p| p.is_file()).and_then(|p| parse(&p)).map(|a| a.name)
}

pub fn launch(app: &App, paths: &[PathBuf]) -> std::io::Result<()> {
    log::info!("[open with] {} {:?}", app.id, paths);
    let mut args: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new("launch"), app.file.as_os_str()];
    args.extend(paths.iter().map(|p| p.as_os_str()));
    fsops::spawn_detached("gio", &args)
}

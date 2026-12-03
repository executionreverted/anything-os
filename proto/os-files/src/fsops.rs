//! Filesystem side of the file manager: listing, kinds, opening, the attic, and the agent inbox.
//! Nothing here deletes user data: "remove" means moving the item to ~/attic with a manifest.
use serde_json::json;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Text,
    Image,
    Code,
    Archive,
    Executable,
    Other,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub kind: Kind,
    pub hidden: bool,
}

fn kind_of(name: &str, is_dir: bool, mode: u32) -> Kind {
    if is_dir {
        return Kind::Folder;
    }
    let lower = name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if lower.ends_with(".tar.gz") || lower.ends_with(".tar.xz") || lower.ends_with(".tar.zst") || lower.ends_with(".tar.bz2") {
        return Kind::Archive;
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff" | "avif" | "heic" => Kind::Image,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "rpm" | "iso" | "img" => Kind::Archive,
        "rs" | "py" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "c" | "h" | "cc" | "cpp" | "hpp" | "go" | "java" | "kt" | "sh" | "bash"
        | "zsh" | "fish" | "lua" | "html" | "css" | "scss" | "rb" | "php" | "swift" | "zig" | "sql" | "ps1" | "vue" | "svelte" => Kind::Code,
        "txt" | "md" | "log" | "csv" | "tsv" | "json" | "yaml" | "yml" | "toml" | "ini" | "conf" | "cfg" | "xml" | "pdf" | "rtf" | "doc"
        | "docx" | "odt" | "lock" | "env" => Kind::Text,
        _ if mode & 0o111 != 0 => Kind::Executable,
        _ if matches!(lower.as_str(), "readme" | "license" | "makefile" | "dockerfile") => Kind::Text,
        _ => Kind::Other,
    }
}

/// Reads a directory: folders first, then case-insensitive by name. Symlinks are followed for type and size.
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let meta = std::fs::metadata(&path).or_else(|_| std::fs::symlink_metadata(&path));
        let (is_dir, size, modified, mode) = match &meta {
            Ok(m) => (m.is_dir(), m.len(), m.modified().ok(), m.permissions().mode()),
            Err(_) => (false, 0, None, 0),
        };
        out.push(Entry { hidden: name.starts_with('.'), kind: kind_of(&name, is_dir, mode), name, path, is_dir, size, modified });
    }
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

pub fn dir_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Runs a program detached from this process (setsid -f), so it outlives the file manager.
fn spawn_detached(program: &str, args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    let mut child = Command::new("setsid")
        .arg("-f")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // `setsid -f` forks and exits right away; reap it so no zombie is left.
    child.wait()?;
    Ok(())
}

pub fn open_file(path: &Path) -> std::io::Result<()> {
    log::info!("[open] xdg-open {}", path.display());
    spawn_detached("xdg-open", &[path.as_os_str()])
}

pub fn open_terminal(dir: &Path) -> std::io::Result<()> {
    log::info!("[open] os-term --working-directory {}", dir.display());
    spawn_detached("os-term", &[std::ffi::OsStr::new("--working-directory"), dir.as_os_str()])
}

/// Appends a request to the shell's inbox (~/.local/state/os-shell/inbox); the shell forwards it to the agent.
pub fn ask_agent(path: &Path) -> std::io::Result<()> {
    write_inbox(&format!("Tell me about this file: {}", path.display()))
}

/// Asks the shell to attach `path` to the agent's prompt as a file chip ("/attach <path>").
pub fn attach_to_agent(path: &Path) -> std::io::Result<()> {
    write_inbox(&format!("/attach {}", path.display()))
}

/// Appends one line to the inbox: control characters are stripped so a path can't inject extra lines,
/// and the line goes out in a single write.
fn write_inbox(line: &str) -> std::io::Result<()> {
    let dir = home().join(".local/state/os-shell");
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("inbox"))?;
    let mut clean: String = line.chars().filter(|c| !c.is_control()).collect();
    clean.push('\n');
    f.write_all(clean.as_bytes())
}

/// Creates "<base>", "<base> 2", ... in `dir`; returns the new path.
pub fn new_folder(dir: &Path, base: &str) -> std::io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let name = if n == 1 { base.to_string() } else { format!("{base} {n}") };
        let p = dir.join(&name);
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 999 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

#[derive(Debug)]
pub enum RenameError {
    Invalid,
    Exists,
    Io(std::io::Error),
}

/// Renames within the same folder. Refuses to overwrite an existing item.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, RenameError> {
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name == "." || new_name == ".." || new_name.contains('/') || new_name.contains('\0') {
        return Err(RenameError::Invalid);
    }
    let to = path.parent().unwrap_or(Path::new("/")).join(new_name);
    if to == path {
        return Ok(to);
    }
    if std::fs::symlink_metadata(&to).is_ok() {
        return Err(RenameError::Exists);
    }
    std::fs::rename(path, &to).map_err(RenameError::Io)?;
    Ok(to)
}

pub fn attic_dir() -> PathBuf {
    home().join("attic")
}

/// Moves `path` to ~/attic/<unix-secs>-<name>/<name> and writes .attic.json next to it.
pub fn move_to_attic(path: &Path) -> std::io::Result<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let abs = std::fs::canonicalize(path.parent().unwrap_or(Path::new("/")))
        .map(|p| p.join(&name))
        .unwrap_or_else(|_| path.to_path_buf());
    let secs = now_secs();
    let mut entry = attic_dir().join(format!("{secs}-{name}"));
    let mut n = 2;
    while entry.exists() {
        entry = attic_dir().join(format!("{secs}-{name}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&entry)?;
    if let Err(e) = move_path(path, &entry.join(&name)) {
        let _ = std::fs::remove_dir(&entry);
        return Err(e);
    }
    let manifest = json!({ "original": abs.to_string_lossy(), "reason": "moved by the user in Files", "discarded_at": secs });
    std::fs::write(entry.join(".attic.json"), manifest.to_string())?;
    log::info!("[attic] {} -> {}", abs.display(), entry.display());
    Ok(entry)
}

/// rename(), falling back to copy + remove across filesystems (EXDEV = 18).
fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            copy_tree(from, to)?;
            let meta = std::fs::symlink_metadata(from)?;
            if meta.is_dir() {
                std::fs::remove_dir_all(from)
            } else {
                std::fs::remove_file(from)
            }
        }
        Err(e) => Err(e),
    }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from)?;
        std::os::unix::fs::symlink(target, to)
    } else if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        std::fs::set_permissions(to, meta.permissions())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// Local time as "YYYY-MM-DD HH:MM".
pub fn format_time(t: SystemTime) -> String {
    let secs = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as libc::time_t,
        Err(_) => return "—".into(),
    };
    // SAFETY: localtime_r only writes into the tm we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    if !ok {
        return "—".into();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

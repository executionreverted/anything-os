//! Filesystem side of the file manager: listing, kinds, sorting, opening, naming and the agent inbox.
//! Everything here is plain blocking code; the UI calls the slow parts from background tasks.
use os_ui::icons::Icon;
use std::cmp::Ordering;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// `~` and `~/...` expanded against $HOME.
pub fn expand_home(text: &str) -> PathBuf {
    let text = text.trim();
    if text == "~" {
        home()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(text)
    }
}

/// The path with $HOME shown as `~`.
pub fn display_path(p: &Path) -> String {
    match p.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Text,
    Pdf,
    Image,
    Video,
    Audio,
    Code,
    Archive,
    Executable,
    Other,
}

impl Kind {
    pub fn icon(self) -> Icon {
        match self {
            Kind::Folder => Icon::Folder,
            Kind::Text => Icon::FileText,
            Kind::Pdf => Icon::ScrollText,
            Kind::Image => Icon::FileImage,
            Kind::Video => Icon::FileVideo,
            Kind::Audio => Icon::FileAudio,
            Kind::Code => Icon::FileCode,
            Kind::Archive => Icon::FileArchive,
            Kind::Executable => Icon::Terminal,
            Kind::Other => Icon::File,
        }
    }

    /// i18n key of the kind's name.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Folder => "k_folder",
            Kind::Text => "k_text",
            Kind::Pdf => "k_pdf",
            Kind::Image => "k_image",
            Kind::Video => "k_video",
            Kind::Audio => "k_audio",
            Kind::Code => "k_code",
            Kind::Archive => "k_archive",
            Kind::Executable => "k_exec",
            Kind::Other => "k_other",
        }
    }

    /// Kinds with a picture preview (thumbnail).
    pub fn has_thumb(self) -> bool {
        matches!(self, Kind::Image | Kind::Pdf | Kind::Video)
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub kind: Kind,
    pub hidden: bool,
    /// Entries inside a folder (folders only; None when unreadable or not counted).
    pub items: Option<usize>,
    /// A second line: the original location of a trashed item, the folder of a search result.
    pub note: Option<String>,
    /// The item's name inside the trash (trash view only).
    pub trash_id: Option<String>,
}

pub fn ext_of(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, e)| e.to_string()).unwrap_or_default()
}

pub fn kind_of(name: &str, is_dir: bool, mode: u32) -> Kind {
    if is_dir {
        return Kind::Folder;
    }
    let lower = name.to_lowercase();
    if [".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2"].iter().any(|s| lower.ends_with(s)) {
        return Kind::Archive;
    }
    match ext_of(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff" | "avif" | "heic" | "heif" | "jxl" => Kind::Image,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" | "ogv" | "wmv" | "flv" => Kind::Video,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff" => Kind::Audio,
        "pdf" => Kind::Pdf,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "rpm" | "iso" | "img" => Kind::Archive,
        "rs" | "py" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "c" | "h" | "cc" | "cpp" | "hpp" | "go" | "java" | "kt" | "sh" | "bash"
        | "zsh" | "fish" | "lua" | "html" | "css" | "scss" | "rb" | "php" | "swift" | "zig" | "sql" | "ps1" | "vue" | "svelte" => Kind::Code,
        "txt" | "md" | "log" | "csv" | "tsv" | "json" | "yaml" | "yml" | "toml" | "ini" | "conf" | "cfg" | "xml" | "rtf" | "doc"
        | "docx" | "odt" | "lock" | "env" => Kind::Text,
        _ if mode & 0o111 != 0 => Kind::Executable,
        _ if matches!(lower.as_str(), "readme" | "license" | "makefile" | "dockerfile") => Kind::Text,
        _ => Kind::Other,
    }
}

/// The MIME type guessed from the name (folders are `inode/directory`).
pub fn mime_of(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return "inode/directory".into();
    }
    mime_guess::from_path(path).first().map(|m| m.essence_str().to_string()).unwrap_or_else(|| "application/octet-stream".into())
}

/// One entry from a path (follows symlinks for type and size).
pub fn entry_of(path: &Path) -> Option<Entry> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let link = std::fs::symlink_metadata(path).ok()?;
    let meta = std::fs::metadata(path).unwrap_or_else(|_| link.clone());
    let is_dir = meta.is_dir();
    Some(Entry {
        hidden: name.starts_with('.'),
        kind: kind_of(&name, is_dir, meta.permissions().mode()),
        name,
        path: path.to_path_buf(),
        is_dir,
        is_link: link.file_type().is_symlink(),
        size: meta.len(),
        modified: meta.modified().ok(),
        items: None,
        note: None,
        trash_id: None,
    })
}

/// Reads a directory (unsorted). Folders get their item count when there are not too many of them.
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out: Vec<Entry> = std::fs::read_dir(dir)?.flatten().filter_map(|e| entry_of(&e.path())).collect();
    let folders = out.iter().filter(|e| e.is_dir).count();
    if folders <= 2000 {
        for e in out.iter_mut().filter(|e| e.is_dir) {
            e.items = std::fs::read_dir(&e.path).ok().map(|rd| rd.take(100_000).count());
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Kind,
}

impl SortKey {
    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
            SortKey::Kind => "kind",
        }
    }

    pub fn parse(s: &str) -> SortKey {
        match s {
            "size" => SortKey::Size,
            "modified" => SortKey::Modified,
            "kind" => SortKey::Kind,
            _ => SortKey::Name,
        }
    }
}

/// Natural order: digit runs compare by value ("file2" < "file10"), letters case-insensitively.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// Folders first, then by `key` (ties by name); `desc` reverses the key, never the folders-first rule.
pub fn sort(entries: &mut [Entry], key: SortKey, desc: bool) {
    entries.sort_by(|a, b| {
        let by_name = || natural_cmp(&a.name, &b.name).then_with(|| a.name.cmp(&b.name));
        let ord = match key {
            SortKey::Name => by_name(),
            SortKey::Size => {
                let size = |e: &Entry| if e.is_dir { e.items.unwrap_or(0) as u64 } else { e.size };
                size(a).cmp(&size(b)).then_with(by_name)
            }
            SortKey::Modified => a.modified.cmp(&b.modified).then_with(by_name),
            SortKey::Kind => a.kind.cmp(&b.kind).then_with(|| ext_of(&a.name).cmp(&ext_of(&b.name))).then_with(by_name),
        };
        b.is_dir.cmp(&a.is_dir).then(if desc { ord.reverse() } else { ord })
    })
}

/// Runs a program detached from this process (setsid -f), so it outlives the file manager.
pub fn spawn_detached(program: &str, args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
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

#[derive(Debug)]
pub enum OpenError {
    /// No app takes this MIME type (xdg-open would give it to $BROWSER).
    NoApp(String),
    Io(std::io::Error),
}

/// Entries that are not an app for a file: os-files itself (it would only show the file again) and
/// its run flow (programs never reach xdg-open from here).
const NOT_OPENERS: &[&str] = &["os-files.desktop", "os-run.desktop"];

/// The MIME type xdg-open would use (`xdg-mime query filetype`, which reads the content too).
fn xdg_filetype(path: &Path) -> Option<String> {
    let out = Command::new("xdg-mime").args(["query", "filetype"]).arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let mime = String::from_utf8_lossy(&out.stdout).split(';').next().unwrap_or_default().trim().to_string();
    (!mime.is_empty()).then_some(mime)
}

/// Is `default` (the desktop id xdg-mime names for a type, if any) an app that opens files?
pub fn opens_files(default: Option<&str>) -> bool {
    default.is_some_and(|id| !id.is_empty() && !NOT_OPENERS.contains(&id))
}

/// Opens `path` with its default app, unless none takes its type (blocking: run it off the UI thread).
/// `default_for` names a type's default desktop id (os-files' apps.rs; fsops.rs is shared by path with
/// other apps that have no app table).
pub fn open_checked(path: &Path, default_for: impl Fn(&str) -> Option<String>) -> Result<(), OpenError> {
    if have("xdg-mime") {
        let mime = xdg_filetype(path).unwrap_or_else(|| mime_of(path, false));
        if !opens_files(default_for(&mime).as_deref()) {
            log::info!("[open] {}: no app for {mime}", path.display());
            return Err(OpenError::NoApp(mime));
        }
    }
    open_file(path).map_err(OpenError::Io)
}

pub fn open_terminal(dir: &Path) -> std::io::Result<()> {
    log::info!("[open] os-term --working-directory {}", dir.display());
    spawn_detached("os-term", &[std::ffi::OsStr::new("--working-directory"), dir.as_os_str()])
}

/// Is `program` on $PATH?
pub fn have(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
        .unwrap_or(false)
}

/// Appends one line to the shell's inbox (~/.local/state/os-shell/inbox); the shell runs slash
/// commands and forwards anything else to the agent. Control characters are stripped so a path
/// can't inject extra lines, and the line goes out in a single write.
pub fn write_inbox(line: &str) -> std::io::Result<()> {
    let dir = home().join(".local/state/os-shell");
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("inbox"))?;
    let mut clean: String = line.chars().filter(|c| !c.is_control()).collect();
    clean.push('\n');
    // Under the inbox lock: the shell reads and empties the file under it too.
    f.lock()?;
    f.write_all(clean.as_bytes())
}

/// Is `name` usable as a single path component?
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !(name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0'))
}

/// A free name in `dir` for `name`: "name", then "name 2.ext", "name 3.ext", ...
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (2..)
        .map(|n| dir.join(format!("{stem} {n}{ext}")))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .expect("an unbounded range always finds a free name")
}

/// Creates a folder (or an empty file) with a free name based on `base`; returns its path.
pub fn create(dir: &Path, base: &str, folder: bool) -> std::io::Result<PathBuf> {
    let p = free_name(dir, base);
    if folder {
        std::fs::create_dir(&p)?;
    } else {
        std::fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
    }
    Ok(p)
}

#[derive(Debug)]
pub enum RenameError {
    Invalid,
    Exists,
    Io(std::io::Error),
}

/// Renames within the same folder. Refuses to overwrite an existing item.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, RenameError> {
    if !valid_name(new_name) {
        return Err(RenameError::Invalid);
    }
    let to = path.parent().unwrap_or(Path::new("/")).join(new_name.trim());
    if to == path {
        return Ok(to);
    }
    if std::fs::symlink_metadata(&to).is_ok() {
        return Err(RenameError::Exists);
    }
    std::fs::rename(path, &to).map_err(RenameError::Io)?;
    Ok(to)
}

/// Owner and group names of a file (from /etc/passwd and /etc/group; numeric when unknown).
pub fn owner_of(meta: &std::fs::Metadata) -> String {
    let lookup = |file: &str, id: u32| {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| {
                text.lines().find_map(|l| {
                    let mut f = l.split(':');
                    let name = f.next()?;
                    (f.nth(1)?.parse::<u32>().ok()? == id).then(|| name.to_string())
                })
            })
            .unwrap_or_else(|| id.to_string())
    };
    format!("{}:{}", lookup("/etc/passwd", meta.uid()), lookup("/etc/group", meta.gid()))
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

fn local_tm(t: SystemTime) -> Option<libc::tm> {
    let secs = t.duration_since(UNIX_EPOCH).ok()?.as_secs() as libc::time_t;
    // SAFETY: localtime_r only writes into the tm we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    ok.then_some(tm)
}

/// Local time as "YYYY-MM-DD HH:MM".
pub fn format_time(t: SystemTime) -> String {
    match local_tm(t) {
        Some(tm) => format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min),
        None => String::new(),
    }
}

/// Local time as "YYYY-MM-DDTHH:MM:SS" (the trash spec's DeletionDate).
pub fn iso_time(t: SystemTime) -> String {
    match local_tm(t) {
        Some(tm) => format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        ),
        None => "1970-01-01T00:00:00".into(),
    }
}

/// Percent-encodes a path for a file:// URI (RFC 3986 unreserved characters and `/` stay).
pub fn uri_encode(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn uri_decode(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

pub fn file_uri(path: &Path) -> String {
    format!("file://{}", uri_encode(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "File2", "file1", "a", "file02b"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["a", "file1", "File2", "file02b", "file10"]);
    }

    #[test]
    fn uri_round_trip() {
        let p = Path::new("/home/u/My Files/şey %20.txt");
        let enc = uri_encode(p);
        assert!(!enc.contains(' '));
        assert_eq!(uri_decode(&enc), p);
    }

    #[test]
    fn only_a_real_app_opens_a_file() {
        assert!(opens_files(Some("org.xfce.mousepad.desktop")));
        assert!(!opens_files(None), "nothing claims it: xdg-open would hand it to the browser");
        assert!(!opens_files(Some("")));
        assert!(!opens_files(Some("os-files.desktop")), "it would only show the file again");
        assert!(!opens_files(Some("os-run.desktop")));
    }

    #[test]
    fn free_names() {
        let dir = std::env::temp_dir().join(format!("os-files-free-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(free_name(&dir, "a.txt"), dir.join("a 2.txt"));
        assert_eq!(free_name(&dir, "b"), dir.join("b"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn list_and_sort_ten_thousand() {
        let dir = std::env::temp_dir().join(format!("os-files-10k-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..10_000 {
            std::fs::write(dir.join(format!("f{i}.txt")), "").unwrap();
        }
        let t = std::time::Instant::now();
        let mut v = list(&dir).unwrap();
        sort(&mut v, SortKey::Name, false);
        assert_eq!(v.len(), 10_000);
        assert_eq!(v[2].name, "f2.txt");
        assert!(t.elapsed().as_millis() < 3000, "{:?}", t.elapsed());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

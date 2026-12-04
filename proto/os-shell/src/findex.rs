//! The launcher's FILES: a small index of the home folder (a few levels deep, hidden folders and
//! build trees skipped) plus the recently used files (~/.local/share/recently-used.xbel), read on a
//! worker thread when the launcher opens and the last read is older than [`STALE`]. The UI thread
//! only searches the list in memory.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Folder levels under home that are read.
const DEPTH: usize = 4;
/// Entries indexed at most (the walk stops there).
const CAP: usize = 20_000;
/// Recent files kept.
const RECENT: usize = 200;
const STALE: Duration = Duration::from_secs(120);
/// Folders never walked into.
const SKIP: &[&str] = &["node_modules", "target", "__pycache__", "venv", ".venv", "build", "dist", "go", "snap"];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FileHit {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    /// Lowercased name.
    name_l: String,
    /// Recently used (from recently-used.xbel): leads ties.
    recent: bool,
}

impl FileHit {
    fn new(path: PathBuf, dir: bool, recent: bool) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some(Self { name_l: crate::i18n::lower(&name), name, path, dir, recent })
    }
}

#[derive(Default)]
struct Shared {
    files: Vec<FileHit>,
    read_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Index {
    shared: Arc<Mutex<Shared>>,
    busy: Arc<AtomicBool>,
    /// Counts the reads (a cached result list built from an older read is stale).
    gen: Arc<AtomicU64>,
}

impl Index {
    /// Re-reads the index on a worker thread when it is stale.
    pub fn refresh(&self) {
        if cfg!(not(target_os = "linux")) {
            return;
        }
        let fresh = self.shared.lock().unwrap_or_else(|e| e.into_inner()).read_at.map_or(false, |t| t.elapsed() < STALE);
        if fresh || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (shared, busy, gen) = (self.shared.clone(), self.busy.clone(), self.gen.clone());
        std::thread::spawn(move || {
            let home = crate::home_dir();
            let mut files = recent_files(&home.join(".local/share/recently-used.xbel"));
            walk(&home, &mut files);
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.files = files;
            s.read_at = Some(Instant::now());
            gen.fetch_add(1, Ordering::AcqRel);
            busy.store(false, Ordering::Release);
        });
    }

    pub fn generation(&self) -> u64 {
        self.gen.load(Ordering::Acquire)
    }

    /// The best files for a lowercased query that `keep` accepts, at most `n`. An empty query lists
    /// the recent files.
    pub fn search(&self, q: &str, n: usize, keep: impl Fn(&Path, bool) -> bool) -> Vec<FileHit> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        rank(&s.files, q, n, keep)
    }
}

/// Orders files for a lowercased query: name prefix, word start, substring, then in-order characters;
/// recent files win ties. A path is listed once.
fn rank(files: &[FileHit], q: &str, n: usize, keep: impl Fn(&Path, bool) -> bool) -> Vec<FileHit> {
    let mut scored: Vec<(i32, &FileHit)> = files
        .iter()
        .filter(|f| keep(&f.path, f.dir))
        .filter_map(|f| {
            let base = if q.is_empty() {
                if f.recent { 0 } else { return None }
            } else {
                score(q, &f.name_l)?
            };
            Some((base + if f.recent { 50 } else { 0 }, f))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    let mut out: Vec<FileHit> = Vec::new();
    for (_, f) in scored {
        if out.iter().all(|o| o.path != f.path) {
            out.push(f.clone());
            if out.len() == n {
                break;
            }
        }
    }
    out
}

fn score(q: &str, name: &str) -> Option<i32> {
    if name.starts_with(q) {
        return Some(1000 - (name.len().saturating_sub(q.len())).min(200) as i32);
    }
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return Some(800);
    }
    if name.contains(q) {
        return Some(600);
    }
    // Several words: every one in the name ("ci log" → ci-run-8812.log).
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.len() > 1 && words.iter().all(|w| name.contains(w)) {
        return Some(500);
    }
    if q.chars().count() >= 3 {
        return crate::launcher::subsequence(q, name).map(|gaps| 300 - gaps.min(250) as i32);
    }
    None
}

fn walk(home: &Path, out: &mut Vec<FileHit>) {
    let mut stack = vec![(home.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if out.len() >= CAP {
                return;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = e.file_type().map_or(false, |t| t.is_dir());
            if is_dir && depth + 1 < DEPTH && !SKIP.contains(&name.as_ref()) {
                stack.push((e.path(), depth + 1));
            }
            out.extend(FileHit::new(e.path(), is_dir, false));
        }
    }
}

/// The recently used files, newest first (the xbel's `href="file://..."` and `modified` stamps).
fn recent_files(path: &Path) -> Vec<FileHit> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    parse_xbel(&text).into_iter().filter(|p| p.exists()).filter_map(|p| {
        let dir = p.is_dir();
        FileHit::new(p, dir, true)
    }).collect()
}

/// The file paths in a recently-used.xbel, newest first.
fn parse_xbel(text: &str) -> Vec<PathBuf> {
    let mut items: Vec<(String, PathBuf)> = Vec::new();
    for chunk in text.split("<bookmark ").skip(1) {
        let attr = |name: &str| -> Option<&str> {
            let at = chunk.find(&format!("{name}=\""))? + name.len() + 2;
            chunk[at..].split('"').next()
        };
        let Some(href) = attr("href").and_then(|h| h.strip_prefix("file://")) else { continue };
        let when = attr("modified").or_else(|| attr("visited")).unwrap_or("").to_string();
        items.push((when, PathBuf::from(unescape_uri(href))));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().map(|(_, p)| p).take(RECENT).collect()
}

/// %XX escapes of a file URI, and the XML entities the xbel writes.
fn unescape_uri(s: &str) -> String {
    let s = s.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"");
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(p: &str, recent: bool) -> FileHit {
        FileHit::new(PathBuf::from(p), false, recent).unwrap()
    }

    #[test]
    fn files_rank_by_name_then_recency() {
        let files = vec![hit("/h/notes.txt", false), hit("/h/ci-run-8812.log", false), hit("/h/old/notes-2019.txt", false), hit("/h/Music/song.mp3", true)];
        let names = |v: Vec<FileHit>| v.into_iter().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!(names(rank(&files, "notes", 5, |_, _| true)), ["notes.txt", "notes-2019.txt"]);
        assert_eq!(names(rank(&files, "ci log", 5, |_, _| true)), ["ci-run-8812.log"]);
        assert_eq!(names(rank(&files, "", 5, |_, _| true)), ["song.mp3"]);
        assert_eq!(names(rank(&files, "s", 5, |p, _| p.extension().map_or(false, |e| e == "mp3"))), ["song.mp3"]);
        assert!(rank(&files, "zz", 5, |_, _| true).is_empty());
    }

    #[test]
    fn recently_used_files_parse() {
        let xbel = r#"<xbel><bookmark href="file:///home/u/a%20b.pdf" added="x" modified="2026-12-01T10:00:00Z" visited="x">
<bookmark href="https://example.com" modified="2026-12-05T10:00:00Z">
<bookmark href="file:///home/u/new.txt" modified="2026-12-04T10:00:00Z"></xbel>"#;
        assert_eq!(parse_xbel(xbel), [PathBuf::from("/home/u/new.txt"), PathBuf::from("/home/u/a b.pdf")]);
    }
}

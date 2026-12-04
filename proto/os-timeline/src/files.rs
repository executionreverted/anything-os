//! Files for the timeline: which paths are never recorded (hidden folders, secrets, temporary files),
//! the folders the shell watches for saves, and the "opened" entries GTK apps leave in
//! `~/.local/share/recently-used.xbel`.
use chrono::DateTime;
use std::path::{Path, PathBuf};

/// Name parts that mark a secret (folded to lowercase).
const SECRET_PARTS: &[&str] = &["secret", "password", "passwd", "credential", "token", "private-key", "id_rsa", "id_ed25519", "id_ecdsa", "wallet"];
/// Extensions of key stores, keys and certificates.
const SECRET_EXT: &[&str] = &["kdbx", "kdb", "key", "pem", "p12", "pfx", "gpg", "asc", "keystore", "env"];
/// Extensions and suffixes of temporary and partial files.
const TEMP_EXT: &[&str] = &["tmp", "temp", "swp", "swo", "part", "crdownload", "lock", "lck", "partial", "download"];

/// True when the path must not be recorded: a hidden part under home (dot folders hold settings, keys
/// and caches), a secret's name, a temporary or partial file, or a path outside home.
pub fn private_path(p: &Path, home: &Path) -> bool {
    let Ok(rel) = p.strip_prefix(home) else { return true };
    let parts: Vec<String> = rel.iter().map(|c| c.to_string_lossy().to_lowercase()).collect();
    if parts.is_empty() || parts.iter().any(|c| c.starts_with('.')) {
        return true;
    }
    let name = parts.last().map(String::as_str).unwrap_or_default();
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
    name.ends_with('~')
        || (name.starts_with('#') && name.ends_with('#'))
        || name.starts_with(".~lock")
        || SECRET_PARTS.iter().any(|s| name.contains(s))
        || SECRET_EXT.contains(&ext)
        || TEMP_EXT.contains(&ext)
        || name == "env"
}

/// The folders watched for saves: the user's XDG folders and common project folders that exist, and
/// their direct subfolders (not hidden), at most `max` in all. Home itself is not watched (its dot files
/// change all the time).
pub fn watched_dirs(home: &Path, max: usize) -> Vec<PathBuf> {
    let top = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "Projects", "projects", "src", "code", "Code", "work", "Work"];
    let mut out = Vec::new();
    for name in top {
        let d = home.join(name);
        if !d.is_dir() || out.contains(&d) {
            continue;
        }
        out.push(d.clone());
        let mut subs: Vec<PathBuf> = std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        subs.sort();
        out.extend(subs);
    }
    out.truncate(max);
    out
}

/// A file a desktop app opened, from recently-used.xbel.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    pub path: String,
    /// The latest moment the file was opened or touched (unix seconds).
    pub t: i64,
    /// The app that touched it last ("" when the file does not say).
    pub app: String,
}

/// The local files in a recently-used.xbel text, each with its latest time and app.
pub fn xbel(text: &str) -> Vec<Opened> {
    let mut out = Vec::new();
    for chunk in text.split("<bookmark ").skip(1) {
        let body = chunk.split("</bookmark>").next().unwrap_or(chunk);
        let head = body.split('>').next().unwrap_or_default();
        let Some(href) = attr(head, "href") else { continue };
        let Some(path) = href.strip_prefix("file://").map(percent_decode) else { continue };
        let mut t = ["added", "modified", "visited"].iter().filter_map(|k| attr(head, k)).filter_map(|s| stamp(&s)).max().unwrap_or(0);
        let mut app = String::new();
        for a in body.split("<bookmark:application ").skip(1) {
            let tag = a.split('>').next().unwrap_or_default();
            let at = attr(tag, "modified").and_then(|s| stamp(&s)).unwrap_or(0);
            if at >= t || app.is_empty() {
                t = t.max(at);
                app = attr(tag, "name").unwrap_or_default();
            }
        }
        out.push(Opened { path, t, app });
    }
    out
}

/// The files opened after `since`, oldest first.
pub fn opened_since(text: &str, since: i64) -> Vec<Opened> {
    let mut v: Vec<Opened> = xbel(text).into_iter().filter(|o| o.t > since).collect();
    v.sort_by_key(|o| o.t);
    v
}

fn attr(tag: &str, key: &str) -> Option<String> {
    let pat = format!(" {key}=\"");
    let start = format!(" {tag}").find(&pat)? + pat.len() - 1;
    let rest = &tag[start..];
    Some(unescape(&rest[..rest.find('"')?]))
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn stamp(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_paths_are_never_recorded() {
        let home = Path::new("/home/u");
        let p = |s: &str| private_path(Path::new(s), home);
        assert!(!p("/home/u/Documents/report.pdf"));
        assert!(!p("/home/u/Projects/os/src/main.rs"));
        assert!(p("/home/u/.ssh/id_ed25519"), "hidden folder");
        assert!(p("/home/u/Projects/app/.env"), "hidden file");
        assert!(p("/home/u/Projects/app/.git/HEAD"));
        assert!(p("/home/u/Documents/Passwords.kdbx"));
        assert!(p("/home/u/Documents/api-token.txt"));
        assert!(p("/home/u/Downloads/movie.mkv.part"));
        assert!(p("/home/u/Documents/notes.md~"));
        assert!(p("/etc/passwd"), "outside home");
        assert!(p("/home/u"), "home itself");
    }

    #[test]
    fn xbel_reads_paths_times_and_apps() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks">
  <bookmark href="file:///home/u/Documents/Q4%20report.pdf" added="2026-12-01T13:00:00.000000Z" modified="2026-12-01T14:05:00.000000Z" visited="2026-12-01T13:00:00.000000Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="application/pdf"/>
      <bookmark:applications>
        <bookmark:application name="Firefox" exec="&apos;firefox %u&apos;" modified="2026-12-01T13:00:00Z" count="1"/>
        <bookmark:application name="Document Viewer" exec="&apos;evince %u&apos;" modified="2026-12-01T14:05:00Z" count="2"/>
      </bookmark:applications></metadata></info>
  </bookmark>
  <bookmark href="https://example.com/x" added="2026-12-01T13:00:00Z" modified="2026-12-01T13:00:00Z" visited="2026-12-01T13:00:00Z"/>
  <bookmark href="file:///home/u/a&amp;b.txt" added="2026-12-02T09:00:00Z" modified="2026-12-02T09:00:00Z" visited="2026-12-02T09:00:00Z"/>
</xbel>"#;
        let v = xbel(text);
        assert_eq!(v.len(), 2, "only local files");
        assert_eq!(v[0].path, "/home/u/Documents/Q4 report.pdf");
        assert_eq!(v[0].app, "Document Viewer", "the app that touched it last");
        assert_eq!(v[0].t, DateTime::parse_from_rfc3339("2026-12-01T14:05:00Z").unwrap().timestamp());
        assert_eq!(v[1].path, "/home/u/a&b.txt");
        assert_eq!(v[1].app, "");
        let since = v[0].t;
        assert_eq!(opened_since(text, since).iter().map(|o| o.path.as_str()).collect::<Vec<_>>(), ["/home/u/a&b.txt"]);
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("/a%20b/%C3%A7ay.txt"), "/a b/çay.txt");
        assert_eq!(percent_decode("/100%"), "/100%");
        assert_eq!(percent_decode("/x%zz"), "/x%zz");
    }
}

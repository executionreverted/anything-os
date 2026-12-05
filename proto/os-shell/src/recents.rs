//! The Verb Launcher's recents (bottom left, under the pads): recent projects (git folders under ~,
//! ~/src, ~/code and ~/projects, by their last commit, like os-workspaces' prompt), the OS agent's recent
//! sessions (the conversations the shell has opened, as the sessions list has them) and the files
//! desktop apps opened lately (recently-used.xbel, as the timeline reads it). Each kind keeps its newest
//! few, then all of them are listed newest first, so one busy kind does not hide the others.
use std::path::{Path, PathBuf};

/// Most of one kind listed.
pub(crate) const PER_KIND: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Project,
    Session,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Recent {
    pub kind: Kind,
    pub name: String,
    /// The dim text after the name: where it is.
    pub detail: String,
    /// The folder or file opened, or the session's id.
    pub target: String,
    /// When it was last used (unix seconds).
    pub t: i64,
}

impl Recent {
    /// Its dot glyph's icon name (bar/dotlogo.rs).
    pub(crate) fn glyph(&self) -> &'static str {
        match self.kind {
            Kind::Project => "code",
            Kind::Session => "bot",
            Kind::File => file_glyph(Path::new(&self.target)),
        }
    }
}

fn file_glyph(p: &Path) -> &'static str {
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" => "image",
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => "music",
        "rs" | "py" | "js" | "ts" | "sh" | "c" | "h" | "go" | "toml" | "json" | "lua" => "code",
        _ => "file-text",
    }
}

/// Each kind's newest `per_kind`, then all newest first.
pub(crate) fn merge(kinds: [Vec<Recent>; 3], per_kind: usize) -> Vec<Recent> {
    let mut out: Vec<Recent> = kinds
        .into_iter()
        .flat_map(|mut v| {
            v.sort_by(|a, b| b.t.cmp(&a.t));
            v.truncate(per_kind);
            v
        })
        .collect();
    out.sort_by(|a, b| b.t.cmp(&a.t));
    out
}

fn mtime(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Git folders under home (one level) and its src, code and projects folders (two levels), newest
/// commit first. A name is listed once.
pub(crate) fn projects(home: &Path) -> Vec<Recent> {
    let mut found: Vec<Recent> = Vec::new();
    for (sub, depth) in [("", 1), ("src", 2), ("code", 2), ("projects", 2)] {
        let mut stack = vec![(if sub.is_empty() { home.to_path_buf() } else { home.join(sub) }, depth)];
        while let Some((d, left)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten().take(500) {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || !p.is_dir() {
                    continue;
                }
                if p.join(".git").exists() {
                    let t = mtime(&p.join(".git/logs/HEAD")).or_else(|| mtime(&p.join(".git/index"))).unwrap_or(0);
                    if !found.iter().any(|r| r.name == name) {
                        let detail = crate::mention::display_path(p.parent().unwrap_or(&p), home);
                        found.push(Recent { kind: Kind::Project, name, detail, target: p.to_string_lossy().into_owned(), t });
                    }
                } else if left > 1 {
                    stack.push((p, left - 1));
                }
            }
        }
    }
    found.sort_by(|a, b| b.t.cmp(&a.t));
    found
}

/// The files in a recently-used.xbel text that still exist, newest first, each once.
pub(crate) fn files(xbel: &str, home: &Path, exists: impl Fn(&Path) -> bool) -> Vec<Recent> {
    let mut opened = os_timeline::files::xbel(xbel);
    opened.sort_by(|a, b| b.t.cmp(&a.t));
    let mut seen = std::collections::HashSet::new();
    opened
        .into_iter()
        .filter(|o| seen.insert(o.path.clone()))
        .filter(|o| exists(Path::new(&o.path)))
        .take(PER_KIND * 4)
        .map(|o| {
            let p = PathBuf::from(&o.path);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| o.path.clone());
            let detail = crate::mention::display_path(p.parent().unwrap_or(&p), home);
            Recent { kind: Kind::File, name, detail, target: o.path, t: o.t }
        })
        .collect()
}

/// The OS agent's sessions as the sessions list has them: (id, title, last used in ms).
pub(crate) fn sessions(list: Vec<(String, String, i64)>, agent: &str) -> Vec<Recent> {
    list.into_iter()
        .map(|(id, title, at_ms)| Recent { kind: Kind::Session, name: title, detail: agent.to_string(), target: id, t: at_ms / 1000 })
        .collect()
}

/// What was used after the recents were last cleared (unix seconds; 0: never cleared).
pub(crate) fn since(list: Vec<Recent>, cleared: i64) -> Vec<Recent> {
    list.into_iter().filter(|r| r.t > cleared).collect()
}

/// Every source, read now (the launcher's apps mode opening), less what was used before the recents
/// were cleared.
pub(crate) fn load(session_list: Vec<(String, String, i64)>, cleared: i64) -> Vec<Recent> {
    let home = crate::home_dir();
    let xbel = std::fs::read_to_string(home.join(".local/share/recently-used.xbel")).unwrap_or_default();
    let agent = crate::i18n::t("agent").to_string();
    let kinds = [projects(&home), sessions(session_list, &agent), files(&xbel, &home, |p| p.is_file())];
    merge(kinds.map(|k| since(k, cleared)), PER_KIND)
}

/// Up and down in the recents (wrapping); None for any other key.
pub(crate) fn step(sel: usize, key: &str, n: usize) -> Option<usize> {
    let n = n.max(1);
    match key {
        "up" => Some((sel + n - 1) % n),
        "down" | "tab" => Some((sel + 1) % n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(kind: Kind, name: &str, t: i64) -> Recent {
        Recent { kind, name: name.into(), detail: String::new(), target: name.into(), t }
    }

    #[test]
    fn each_kind_keeps_its_newest_then_all_are_newest_first() {
        let projects = vec![r(Kind::Project, "os", 50), r(Kind::Project, "old", 1), r(Kind::Project, "web", 40), r(Kind::Project, "cli", 30)];
        let sessions = vec![r(Kind::Session, "plan", 45)];
        let files = vec![r(Kind::File, "a.png", 60), r(Kind::File, "b.txt", 10)];
        let out = merge([projects, sessions, files], 3);
        let names: Vec<&str> = out.iter().map(|r| r.name.as_str()).collect();
        // The oldest project falls off (three per kind); the rest interleave by time.
        assert_eq!(names, ["a.png", "os", "plan", "web", "cli", "b.txt"]);
    }

    #[test]
    fn recent_files_are_the_xbel_files_that_still_exist_newest_first() {
        let xbel = r#"<xbel>
<bookmark href="file:///home/u/doc/a%20b.txt" added="2026-12-01T10:00:00Z" modified="2026-12-01T10:00:00Z" visited="2026-12-01T10:00:00Z"></bookmark>
<bookmark href="file:///home/u/pic/c.png" added="2026-12-03T10:00:00Z" modified="2026-12-03T10:00:00Z" visited="2026-12-03T10:00:00Z"></bookmark>
<bookmark href="file:///home/u/gone.txt" added="2026-12-04T10:00:00Z" modified="2026-12-04T10:00:00Z" visited="2026-12-04T10:00:00Z"></bookmark>
<bookmark href="https://example.com/x" added="2026-12-04T10:00:00Z"></bookmark>
</xbel>"#;
        let out = files(xbel, Path::new("/home/u"), |p| !p.ends_with("gone.txt"));
        let got: Vec<(&str, &str)> = out.iter().map(|r| (r.name.as_str(), r.detail.as_str())).collect();
        assert_eq!(got, [("c.png", "~/pic"), ("a b.txt", "~/doc")]);
        assert_eq!(out[0].glyph(), "image");
        assert_eq!(out[1].glyph(), "file-text");
    }

    #[test]
    fn projects_are_git_folders_by_their_last_commit() {
        let home = std::env::temp_dir().join(format!("os-recents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for p in ["alpha/.git/logs", "src/beta/.git/logs", "src/nested/gamma/.git", "notes", ".hidden/.git"] {
            std::fs::create_dir_all(home.join(p)).unwrap();
        }
        std::fs::write(home.join("alpha/.git/logs/HEAD"), "x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(home.join("src/beta/.git/logs/HEAD"), "x").unwrap();
        let got: Vec<String> = projects(&home).into_iter().map(|r| format!("{} {}", r.name, r.detail)).collect();
        let _ = std::fs::remove_dir_all(&home);
        // gamma has no commit log (time 0), so it is last; .hidden and notes are not projects.
        assert_eq!(got, ["beta ~/src", "alpha ~", "gamma ~/src/nested"]);
    }

    #[test]
    fn sessions_are_listed_by_their_title_and_age_in_seconds() {
        let out = sessions(vec![("s1".into(), "Plan the week".into(), 9_000)], "AGENT");
        assert_eq!(out, [Recent { kind: Kind::Session, name: "Plan the week".into(), detail: "AGENT".into(), target: "s1".into(), t: 9 }]);
        assert_eq!(out[0].glyph(), "bot");
    }

    #[test]
    fn clearing_hides_what_was_used_before_it() {
        let projects = vec![r(Kind::Project, "os", 50), r(Kind::Project, "old", 0)];
        let files = vec![r(Kind::File, "a.png", 60), r(Kind::File, "b.txt", 40)];
        let sessions = vec![r(Kind::Session, "plan", 45)];
        // Never cleared: everything that was used.
        assert_eq!(since(projects.clone(), 0).len(), 1);
        // Cleared at 45: only what came after (one used at the very moment is gone too).
        let out = merge([since(projects, 45), since(sessions, 45), since(files, 45)], 3);
        let names: Vec<&str> = out.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a.png", "os"]);
    }

    #[test]
    fn up_and_down_wrap_in_the_recents() {
        assert_eq!(step(0, "up", 4), Some(3));
        assert_eq!(step(3, "down", 4), Some(0));
        assert_eq!(step(1, "enter", 4), None);
    }
}

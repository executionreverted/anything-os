//! os-notes: the user's second brain, a folder of Markdown notes that Obsidian, the OS's note view
//! (os-note), the vault tiles and the agent (os-mcp notes_*) all read and write as plain files.
//!
//! Where the vault is ([`locate`]): `$OS_NOTES_VAULT` when set; else the vault Obsidian has open (its
//! own ~/.config/obsidian/obsidian.json: the `open` one, else the newest, whose folder exists); else
//! ~/Notes. os-theme resolves it the same way when it seeds the vault and themes Obsidian.
//!
//! Every path from outside is vault-relative and confined ([`Vault::path`]): no absolute paths, no
//! `..`, no hidden parts (`.obsidian`, `.trash`), only `.md` notes, and the canonical result (symlinks
//! followed) must stay inside the canonical vault.
//!
//! Notes link with `[[Target]]`, `[[Target|alias]]`, `[[Target#Heading]]` (and `![[embeds]]`) or
//! `[text](Other.md)`; tags are `#tag` (not all digits) or a front matter `tags:` list ([`parse`]).
//! Daily notes are `Daily/YYYY-MM-DD.md` ([`daily_rel`]).
pub mod graph;
pub mod parse;
pub mod tiles;

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

pub use parse::{links, tags, title, toggle_task};

/// Notes read at most in one walk of the vault.
pub const NOTES_MAX: usize = 5000;
/// A note larger than this is not read (a pasted log, an export).
pub const NOTE_BYTES_MAX: u64 = 2 * 1024 * 1024;
/// Folder depth a walk goes to.
const DEPTH_MAX: usize = 12;
/// The daily notes' folder.
pub const DAILY_DIR: &str = "Daily";

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn config_dir(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".config"))
}

/// The vault Obsidian has open, from its obsidian.json: the `open` one, else the newest (`ts`), among
/// those whose folder `exists`.
pub fn from_obsidian(json: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut vaults: Vec<(bool, i64, PathBuf)> = v["vaults"]
        .as_object()?
        .values()
        .filter_map(|x| {
            let p = PathBuf::from(x["path"].as_str()?);
            (p.is_absolute() && exists(&p)).then(|| (x["open"].as_bool() == Some(true), x["ts"].as_i64().unwrap_or(0), p))
        })
        .collect();
    vaults.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    vaults.into_iter().next().map(|(_, _, p)| p)
}

/// Where the vault is for this `home` (see the module doc); `env` is `$OS_NOTES_VAULT`.
pub fn locate_in(home: &Path, env: Option<&str>, obsidian_json: Option<&str>, exists: impl Fn(&Path) -> bool) -> PathBuf {
    if let Some(e) = env.map(str::trim).filter(|e| !e.is_empty()) {
        return PathBuf::from(e);
    }
    obsidian_json.and_then(|j| from_obsidian(j, exists)).unwrap_or_else(|| home.join("Notes"))
}

/// The user's vault (it may not exist yet).
pub fn locate() -> PathBuf {
    let home = home();
    let json = std::fs::read_to_string(config_dir(&home).join("obsidian/obsidian.json")).ok();
    let env = std::env::var("OS_NOTES_VAULT").ok();
    locate_in(&home, env.as_deref(), json.as_deref(), |p| p.is_dir())
}

/// `Daily/YYYY-MM-DD.md` for a local date.
pub fn daily_rel(date: chrono::NaiveDate) -> String {
    format!("{DAILY_DIR}/{}.md", date.format("%Y-%m-%d"))
}

/// Today's daily note, vault-relative.
pub fn today_rel() -> String {
    daily_rel(chrono::Local::now().date_naive())
}

/// One note in the vault.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Vault-relative, '/'-separated, with its `.md`.
    pub rel: String,
    /// Unix seconds of its last change.
    pub modified: u64,
    pub bytes: u64,
}

impl Note {
    /// The file name without `.md`: what a `[[wikilink]]` names.
    pub fn stem(&self) -> &str {
        let name = self.rel.rsplit('/').next().unwrap_or(&self.rel);
        name.strip_suffix(".md").unwrap_or(name)
    }
}

/// The vault: a folder of notes.
#[derive(Clone, Debug)]
pub struct Vault {
    pub root: PathBuf,
}

impl Vault {
    pub fn open() -> Vault {
        Vault { root: locate() }
    }

    pub fn at(root: impl Into<PathBuf>) -> Vault {
        Vault { root: root.into() }
    }

    pub fn exists(&self) -> bool {
        self.root.is_dir()
    }

    fn canonical_root(&self) -> Result<PathBuf, String> {
        self.root.canonicalize().map_err(|_| format!("the notes vault {} does not exist yet", self.root.display()))
    }

    /// A vault-relative note name as a checked relative path: `.md` added when it has no extension;
    /// absolute paths, `..`, hidden parts and other extensions refused.
    pub fn clean(rel: &str) -> Result<PathBuf, String> {
        let rel = rel.trim().trim_start_matches("./");
        if rel.is_empty() {
            return Err("a note path is needed (vault-relative, e.g. \"Projects/Plan.md\")".into());
        }
        if rel.starts_with('/') || rel.starts_with('~') || rel.contains('\\') || rel.chars().any(char::is_control) {
            return Err(format!("\"{rel}\": a note path is relative to the vault (e.g. \"Projects/Plan.md\")"));
        }
        let mut out = PathBuf::new();
        for c in Path::new(rel).components() {
            match c {
                Component::Normal(part) => {
                    let s = part.to_string_lossy();
                    if s.starts_with('.') {
                        return Err(format!("\"{rel}\": hidden folders and files of the vault are off limits"));
                    }
                    out.push(part);
                }
                Component::CurDir => {}
                _ => return Err(format!("\"{rel}\": a note path may not leave the vault")),
            }
        }
        match out.extension().and_then(|e| e.to_str()) {
            Some("md") => {}
            None => {
                let name = format!("{}.md", out.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
                out.set_file_name(name);
            }
            Some(other) => return Err(format!("\"{rel}\": notes are Markdown (.md), not .{other}")),
        }
        Ok(out)
    }

    /// The absolute path of a note, confined to the vault: the path as cleaned, then its canonical form
    /// (or, for a note not written yet, its nearest existing folder's) must lie inside the canonical
    /// vault, so a symlink cannot lead out.
    pub fn path(&self, rel: &str) -> Result<PathBuf, String> {
        let clean = Self::clean(rel)?;
        let root = self.canonical_root()?;
        let full = root.join(&clean);
        let inside = |p: &Path| p.starts_with(&root);
        match std::fs::symlink_metadata(&full) {
            Ok(_) => {
                let real = full.canonicalize().map_err(|e| format!("{}: {e}", clean.display()))?;
                if !inside(&real) {
                    return Err(format!("\"{}\" leads outside the vault", clean.display()));
                }
                if !real.is_file() {
                    return Err(format!("\"{}\" is not a note file", clean.display()));
                }
                Ok(real)
            }
            Err(_) => {
                // Not there yet: its nearest existing folder decides.
                let mut dir = full.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
                while std::fs::symlink_metadata(&dir).is_err() {
                    dir = dir.parent().map(Path::to_path_buf).ok_or("the note's folder is outside the vault")?;
                }
                let real = dir.canonicalize().map_err(|e| e.to_string())?;
                if !inside(&real) || !real.is_dir() {
                    return Err(format!("\"{}\" leads outside the vault", clean.display()));
                }
                Ok(full)
            }
        }
    }

    /// The vault-relative name of an absolute path inside the vault.
    pub fn rel(&self, abs: &Path) -> Option<String> {
        let root = self.canonical_root().ok()?;
        let abs = abs.canonicalize().unwrap_or_else(|_| abs.to_path_buf());
        let rel = abs.strip_prefix(&root).or_else(|_| abs.strip_prefix(&self.root)).ok()?;
        let s = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        Self::clean(&s).ok().map(|_| s)
    }

    /// Every note, newest first. Hidden folders are skipped and symlinked folders are not followed.
    pub fn notes(&self) -> Vec<Note> {
        let mut out = Vec::new();
        let Ok(root) = self.canonical_root() else { return out };
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                if out.len() >= NOTES_MAX {
                    break;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = e.file_type() else { continue };
                let path = e.path();
                if ft.is_dir() {
                    if depth < DEPTH_MAX {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                if !name.ends_with(".md") {
                    continue;
                }
                // A symlinked note counts only when it points inside the vault.
                let meta = if ft.is_symlink() {
                    match path.canonicalize() {
                        Ok(real) if real.starts_with(&root) => std::fs::metadata(&real),
                        _ => continue,
                    }
                } else {
                    e.metadata()
                };
                let Ok(meta) = meta else { continue };
                if !meta.is_file() {
                    continue;
                }
                let rel = path.strip_prefix(&root).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
                let Ok(rel) = rel else { continue };
                let modified = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                out.push(Note { rel, modified, bytes: meta.len() });
            }
        }
        out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.rel.cmp(&b.rel)));
        out
    }

    /// A note's text.
    pub fn read(&self, rel: &str) -> Result<String, String> {
        let path = self.path(rel)?;
        let meta = std::fs::metadata(&path).map_err(|_| format!("no note \"{rel}\""))?;
        if meta.len() > NOTE_BYTES_MAX {
            return Err(format!("\"{rel}\" is too large to read here ({} KB)", meta.len() / 1024));
        }
        std::fs::read_to_string(&path).map_err(|e| format!("{rel}: {e}"))
    }

    /// A note's text, or "" when it is not written yet.
    pub fn read_or_empty(&self, rel: &str) -> Result<String, String> {
        let path = self.path(rel)?;
        if !path.exists() {
            return Ok(String::new());
        }
        self.read(rel)
    }

    /// Writes a new note; an existing one is never replaced.
    pub fn create(&self, rel: &str, text: &str) -> Result<String, String> {
        let path = self.path(rel)?;
        if path.exists() {
            return Err(format!("\"{}\" exists already: append to it instead", self.rel(&path).unwrap_or_else(|| rel.to_string())));
        }
        write_atomic(&path, text.as_bytes())?;
        Ok(self.rel(&path).unwrap_or_else(|| rel.to_string()))
    }

    /// Adds text at the end of a note (made when missing), on a line of its own.
    pub fn append(&self, rel: &str, text: &str) -> Result<String, String> {
        let path = self.path(rel)?;
        let old = if path.exists() { self.read(rel)? } else { String::new() };
        let new = appended(&old, text);
        write_atomic(&path, new.as_bytes())?;
        Ok(self.rel(&path).unwrap_or_else(|| rel.to_string()))
    }

    /// Replaces a note's text, but only while it still reads `expected` (what the caller last saw): a
    /// change made meanwhile (in Obsidian) is never overwritten.
    pub fn replace(&self, rel: &str, expected: &str, text: &str) -> Result<(), String> {
        let current = self.read_or_empty(rel)?;
        if current != expected {
            return Err(format!("\"{rel}\" changed meanwhile; read it again"));
        }
        if current == text {
            return Ok(());
        }
        write_atomic(&self.path(rel)?, text.as_bytes())
    }

    /// Ticks or unticks the task on `line` (0-based) of a note, in place: one character changes.
    pub fn toggle(&self, rel: &str, line: usize) -> Result<String, String> {
        let old = self.read(rel)?;
        let new = toggle_task(&old, line).ok_or_else(|| format!("line {} of \"{rel}\" is no task", line + 1))?;
        write_atomic(&self.path(rel)?, new.as_bytes())?;
        Ok(new)
    }

    /// The note a `[[wikilink]]` target names: a vault path (with or without `.md`), else the note
    /// whose file name matches (case aside; the shortest path wins, as in Obsidian).
    pub fn find(&self, target: &str, notes: &[Note]) -> Option<String> {
        let t = target.trim().trim_start_matches('/');
        let t = t.split(['#', '|']).next().unwrap_or(t).trim();
        if t.is_empty() {
            return None;
        }
        let with_md = if t.ends_with(".md") { t.to_string() } else { format!("{t}.md") };
        if let Some(n) = notes.iter().find(|n| n.rel == with_md || n.rel.eq_ignore_ascii_case(&with_md)) {
            return Some(n.rel.clone());
        }
        let stem = with_md.rsplit('/').next().unwrap_or(&with_md).trim_end_matches(".md").to_lowercase();
        notes.iter().filter(|n| n.stem().to_lowercase() == stem).min_by_key(|n| (n.rel.matches('/').count(), n.rel.len())).map(|n| n.rel.clone())
    }

    /// The notes that link to `rel`, and the outgoing links of `rel` (resolved where a note exists;
    /// an unresolved target is kept as written).
    pub fn links_of(&self, rel: &str) -> Result<Links, String> {
        let notes = self.notes();
        let me = self.rel(&self.path(rel)?).unwrap_or_else(|| rel.to_string());
        let text = self.read(&me)?;
        let outgoing = parse::links(&text)
            .into_iter()
            .map(|t| match self.find(&t, &notes) {
                Some(r) => Target { name: t, rel: Some(r) },
                None => Target { name: t, rel: None },
            })
            .fold(Vec::<Target>::new(), |mut acc, t| {
                if !acc.iter().any(|a| a.name == t.name) {
                    acc.push(t);
                }
                acc
            });
        let mut backlinks = Vec::new();
        for n in notes.iter().filter(|n| n.rel != me && n.bytes <= NOTE_BYTES_MAX) {
            let Ok(t) = self.read(&n.rel) else { continue };
            if parse::links(&t).iter().any(|l| self.find(l, &notes).as_deref() == Some(me.as_str())) {
                backlinks.push(n.rel.clone());
            }
        }
        Ok(Links { rel: me, outgoing, backlinks })
    }
}

/// A link a note makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// As written in the note.
    pub name: String,
    /// The note it reaches, when there is one.
    pub rel: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Links {
    pub rel: String,
    pub outgoing: Vec<Target>,
    pub backlinks: Vec<String>,
}

/// `old` with `text` added as a line of its own (no blank line run grows, the file ends in a newline).
pub fn appended(old: &str, text: &str) -> String {
    let text = text.trim_end_matches(['\n', '\r']);
    let mut out = String::with_capacity(old.len() + text.len() + 2);
    out.push_str(old);
    if !old.is_empty() && !old.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(text);
    out.push('\n');
    out
}

/// Through a temp file beside it and a rename: Obsidian never reads half a note.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.os-tmp"));
    (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })()
    .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// One search hit.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub rel: String,
    pub title: String,
    /// 1-based line numbers and their text (trimmed), the first few.
    pub lines: Vec<(usize, String)>,
    pub tags: Vec<String>,
    pub score: usize,
}

/// What to look for.
#[derive(Clone, Debug, Default)]
pub struct Query {
    /// Words: a note with ANY of them matches (case aside); more of them rank it higher.
    pub words: String,
    /// A case-insensitive regex over the text.
    pub pattern: Option<String>,
    /// Only notes with this tag (without `#`).
    pub tag: Option<String>,
    /// Only notes linking to this note (its file name or path).
    pub links_to: Option<String>,
    pub limit: usize,
}

impl Vault {
    /// Full text search over the vault: words (any), a regex, a tag, a link target. Title hits and
    /// more matching words rank first, then the newest.
    pub fn search(&self, q: &Query) -> Result<Vec<Hit>, String> {
        let re = match q.pattern.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => Some(regex::RegexBuilder::new(p).case_insensitive(true).size_limit(1 << 20).build().map_err(|e| format!("pattern is not a valid regex: {e}"))?),
            None => None,
        };
        let words: Vec<String> = q.words.split_whitespace().map(|w| w.trim_start_matches('#').to_lowercase()).filter(|w| !w.is_empty()).collect();
        let tag = q.tag.as_deref().map(|t| t.trim().trim_start_matches('#').to_lowercase()).filter(|t| !t.is_empty());
        let notes = self.notes();
        let target = q.links_to.as_deref().and_then(|t| self.find(t, &notes));
        if q.links_to.is_some() && target.is_none() {
            return Err(format!("no note \"{}\" to find links to", q.links_to.as_deref().unwrap_or("")));
        }
        let mut hits = Vec::new();
        for n in notes.iter().filter(|n| n.bytes <= NOTE_BYTES_MAX) {
            let Ok(text) = self.read(&n.rel) else { continue };
            let tags = parse::tags(&text);
            if let Some(t) = &tag {
                if !tags.iter().any(|x| x.to_lowercase() == *t || x.to_lowercase().starts_with(&format!("{t}/"))) {
                    continue;
                }
            }
            if let Some(target) = &target {
                if !parse::links(&text).iter().any(|l| self.find(l, &notes).as_deref() == Some(target.as_str())) {
                    continue;
                }
            }
            let title = parse::title(&n.rel, &text);
            let lower_title = title.to_lowercase();
            let mut score = 0;
            let mut lines = Vec::new();
            for (i, line) in text.lines().enumerate() {
                let l = line.to_lowercase();
                let by_words = words.iter().filter(|w| l.contains(w.as_str())).count();
                let by_re = re.as_ref().is_some_and(|r| r.is_match(line));
                if by_words > 0 || by_re {
                    score += by_words + usize::from(by_re);
                    if lines.len() < 3 {
                        lines.push((i + 1, line.trim().chars().take(160).collect()));
                    }
                }
            }
            score += 3 * words.iter().filter(|w| lower_title.contains(w.as_str()) || n.rel.to_lowercase().contains(w.as_str())).count();
            score += 2 * words.iter().filter(|w| tags.iter().any(|t| t.to_lowercase() == **w)).count();
            let filtered = tag.is_some() || target.is_some();
            let asked = !words.is_empty() || re.is_some();
            if asked && score == 0 {
                continue;
            }
            if !asked && !filtered {
                // No query: the newest notes.
                score = 0;
            }
            hits.push(Hit { rel: n.rel.clone(), title, lines, tags, score });
        }
        // Stable: within one score the walk's newest-first order stays.
        hits.sort_by(|a, b| b.score.cmp(&a.score));
        hits.truncate(q.limit.clamp(1, 200));
        Ok(hits)
    }
}

#[cfg(test)]
pub(crate) mod testvault {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A temp vault removed when dropped (its own fresh folder under the temp dir).
    pub struct Temp {
        pub dir: PathBuf,
        pub vault: Vault,
    }

    impl Temp {
        pub fn new(files: &[(&str, &str)]) -> Temp {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!("os-notes-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&dir);
            let root = dir.join("vault");
            std::fs::create_dir_all(&root).unwrap();
            for (rel, text) in files {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            Temp { vault: Vault::at(&root), dir }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            if self.dir.starts_with(std::env::temp_dir()) && self.dir.to_string_lossy().contains("os-notes-test-") {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testvault::Temp;
    use super::*;

    #[test]
    fn the_vault_is_the_env_then_obsidians_open_one_then_notes() {
        let home = Path::new("/home/ada");
        let json = r#"{"vaults":{"a1":{"path":"/home/ada/Old","ts":5},"b2":{"path":"/home/ada/Brain","ts":3,"open":true},"c3":{"path":"/gone","ts":9,"open":true}}}"#;
        let exists = |p: &Path| p != Path::new("/gone");
        assert_eq!(locate_in(home, Some("/data/v"), Some(json), exists), PathBuf::from("/data/v"));
        assert_eq!(locate_in(home, Some("  "), Some(json), exists), PathBuf::from("/home/ada/Brain"), "the open one whose folder exists");
        let none_open = r#"{"vaults":{"a1":{"path":"/home/ada/Old","ts":5},"b2":{"path":"/home/ada/New","ts":7}}}"#;
        assert_eq!(locate_in(home, None, Some(none_open), exists), PathBuf::from("/home/ada/New"), "else the newest");
        assert_eq!(locate_in(home, None, Some(r#"{"vaults":{"x":{"path":"/gone","open":true}}}"#), exists), PathBuf::from("/home/ada/Notes"));
        assert_eq!(locate_in(home, None, Some("not json"), exists), PathBuf::from("/home/ada/Notes"));
        assert_eq!(locate_in(home, None, Some(r#"{"vaults":{"x":{"path":"rel/path","open":true}}}"#), |_| true), PathBuf::from("/home/ada/Notes"), "relative paths are ignored");
        assert_eq!(locate_in(home, None, None, exists), PathBuf::from("/home/ada/Notes"));
    }

    #[test]
    fn paths_stay_inside_the_vault() {
        let t = Temp::new(&[("Plan.md", "# Plan"), ("Projects/Os.md", "x")]);
        let v = &t.vault;
        let root = v.root.canonicalize().unwrap();
        assert_eq!(v.path("Plan").unwrap(), root.join("Plan.md"));
        assert_eq!(v.path("Projects/Os.md").unwrap(), root.join("Projects/Os.md"));
        assert_eq!(v.path("New/Idea").unwrap(), root.join("New/Idea.md"), "a note not written yet");
        for bad in ["../x.md", "Projects/../../x.md", "/etc/passwd", "~/x.md", ".obsidian/app.json", "Projects/.hidden.md", "a\\b.md", "x.txt", "", "a\nb"] {
            assert!(v.path(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(v.rel(&root.join("Projects/Os.md")).as_deref(), Some("Projects/Os.md"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_lead_out() {
        let t = Temp::new(&[("In.md", "in")]);
        let outside = t.dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("Secret.md"), "secret").unwrap();
        std::os::unix::fs::symlink(&outside, t.vault.root.join("Out")).unwrap();
        std::os::unix::fs::symlink(outside.join("Secret.md"), t.vault.root.join("Leak.md")).unwrap();
        std::os::unix::fs::symlink(t.vault.root.join("In.md"), t.vault.root.join("Alias.md")).unwrap();
        assert!(t.vault.path("Out/Secret.md").is_err());
        assert!(t.vault.path("Out/New.md").is_err(), "a new note through a symlinked folder");
        assert!(t.vault.path("Leak.md").is_err());
        assert!(t.vault.read("Leak.md").is_err());
        assert!(t.vault.append("Out/New.md", "x").is_err());
        assert!(!outside.join("New.md").exists());
        assert_eq!(t.vault.read("Alias.md").unwrap(), "in", "a link inside the vault is fine");
        let rels: Vec<String> = t.vault.notes().into_iter().map(|n| n.rel).collect();
        assert!(rels.contains(&"In.md".to_string()) && rels.contains(&"Alias.md".to_string()));
        assert!(!rels.iter().any(|r| r.contains("Secret") || r.contains("Leak")), "{rels:?}");
    }

    #[test]
    fn writes_create_append_and_never_replace() {
        let t = Temp::new(&[("Inbox.md", "first")]);
        let v = &t.vault;
        assert_eq!(v.create("Ideas/Garden", "# Garden\n").unwrap(), "Ideas/Garden.md");
        assert!(v.create("Ideas/Garden.md", "again").is_err(), "never replaced");
        assert_eq!(v.read("Ideas/Garden").unwrap(), "# Garden\n");
        v.append("Inbox", "- second").unwrap();
        assert_eq!(v.read("Inbox").unwrap(), "first\n- second\n");
        v.append("Daily/2026-12-05.md", "- new day").unwrap();
        assert_eq!(v.read("Daily/2026-12-05").unwrap(), "- new day\n");
        assert!(v.replace("Inbox", "stale", "x").is_err(), "a change made meanwhile is kept");
        v.replace("Inbox", "first\n- second\n", "first\n").unwrap();
        assert_eq!(v.read("Inbox").unwrap(), "first\n");
        // No temp file is left beside the note.
        assert!(std::fs::read_dir(&v.root).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains("os-tmp")));
    }

    #[test]
    fn the_daily_note_path() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 1, 9).unwrap();
        assert_eq!(daily_rel(d), "Daily/2026-01-09.md");
        assert!(Vault::clean(&daily_rel(d)).is_ok());
        assert!(today_rel().starts_with("Daily/20") && today_rel().ends_with(".md"));
    }

    #[test]
    fn a_checkbox_toggles_by_one_character_in_the_file() {
        let text = "# Today\n- [ ] call Ada\n- [x] ship\n";
        let t = Temp::new(&[("Daily/2026-12-05.md", text)]);
        let after = t.vault.toggle("Daily/2026-12-05.md", 1).unwrap();
        let on_disk = std::fs::read(t.vault.path("Daily/2026-12-05.md").unwrap()).unwrap();
        assert_eq!(on_disk, after.as_bytes());
        assert_eq!(on_disk.len(), text.len());
        let differ: Vec<usize> = text.bytes().zip(on_disk.iter()).enumerate().filter(|(_, (a, b))| a != *b).map(|(i, _)| i).collect();
        assert_eq!(differ, vec![text.find("[ ]").unwrap() + 1], "exactly one character");
        assert_eq!(on_disk[differ[0]], b'x');
        assert!(t.vault.toggle("Daily/2026-12-05.md", 0).is_err(), "a heading is no task");
        t.vault.toggle("Daily/2026-12-05.md", 1).unwrap();
        assert_eq!(t.vault.read("Daily/2026-12-05.md").unwrap(), text, "and back");
    }

    #[test]
    fn links_and_backlinks() {
        let t = Temp::new(&[
            ("Home.md", "See [[Projects/Os]] and [[Garden|my garden]], [[Missing]], [x](Ideas/Garden.md) and [web](https://x.example/a.md)."),
            ("Ideas/Garden.md", "Back to [[home]] #idea"),
            ("Projects/Os.md", "```\n[[Home]] in code is no link\n```\n"),
        ]);
        let l = t.vault.links_of("Home").unwrap();
        let names: Vec<(&str, Option<&str>)> = l.outgoing.iter().map(|x| (x.name.as_str(), x.rel.as_deref())).collect();
        assert_eq!(names, vec![("Projects/Os", Some("Projects/Os.md")), ("Garden", Some("Ideas/Garden.md")), ("Missing", None), ("Ideas/Garden.md", Some("Ideas/Garden.md"))]);
        assert_eq!(l.backlinks, vec!["Ideas/Garden.md".to_string()], "the code block's link does not count");
        assert_eq!(t.vault.links_of("Ideas/Garden").unwrap().backlinks, vec!["Home.md".to_string()]);
    }

    #[test]
    fn search_finds_words_patterns_tags_and_links() {
        let t = Temp::new(&[
            ("Meeting.md", "# Standup\nTalked to Ahmet at 18:00 #work\n"),
            ("Shop.md", "- [ ] milk\n#home/errands"),
            ("Ref.md", "[[Meeting]]"),
        ]);
        let v = &t.vault;
        let q = |words: &str| Query { words: words.into(), limit: 20, ..Default::default() };
        let hits = v.search(&q("ahmet görüşme")).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "Meeting.md");
        assert_eq!(hits[0].title, "Standup");
        assert_eq!(hits[0].lines, vec![(2, "Talked to Ahmet at 18:00 #work".to_string())]);
        let re = v.search(&Query { pattern: Some(r"\d{1,2}:\d{2}".into()), limit: 20, ..Default::default() }).unwrap();
        assert_eq!(re.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(), vec!["Meeting.md"]);
        let home = v.search(&Query { tag: Some("#home".into()), limit: 20, ..Default::default() }).unwrap();
        assert_eq!(home.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(), vec!["Shop.md"], "a nested tag counts under its parent");
        let to = v.search(&Query { links_to: Some("Meeting".into()), limit: 20, ..Default::default() }).unwrap();
        assert_eq!(to.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(), vec!["Ref.md"]);
        assert!(v.search(&Query { pattern: Some("(".into()), limit: 5, ..Default::default() }).is_err());
        assert_eq!(v.search(&q("")).unwrap().len(), 3, "no query: every note, newest first");
    }
}

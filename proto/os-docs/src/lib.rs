//! Scrolls: documents the agent writes for the user to read at leisure (a report, a plan, research,
//! the morning brief). Each one is a folder under `~/artifacts/docs/<id>/` (OS_ARTIFACTS moves
//! `~/artifacts`) holding every version as its own file (`v1.md`, `v2.md`, ...) and `meta.json`:
//! `{"title", "kind", "created", "updated", "pinned", "versions", "summary"}` (unix seconds; `summary`
//! is one line on what the user asked for). A new version's file is written first and meta.json last,
//! through a rename, so a reader never sees a version that is not there; meta.json is what os-scroll
//! watches for live updates.
//!
//! `docs` sits next to the desktop's tile folders (`~/artifacts/<tile-id>/view.json`): it has no
//! view.json, so the desktop skips it, and os-mcp does not let a tile take the id `docs` (RESERVED).
//!
//! Path safety: an id is 1-64 characters of `a-z`, `0-9` and `-` (no dots, no slashes), a version is a
//! number, and a folder that is a symbolic link (the docs folder or a document's) is refused, so nothing
//! here reads or writes outside the docs folder.
//!
//! Used by os-mcp (the artifact_* tools), os-shell (the artifacts panel) and os-scroll (the reader).
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The folder under ~/artifacts, and so the tile id no tile may take.
pub const RESERVED: &str = "docs";
/// Kinds of document (Markdown first; html, svg or code may follow).
pub const KINDS: &[&str] = &["markdown"];
/// The largest document body (bytes).
pub const MAX_BYTES: usize = 512 * 1024;
pub const TITLE_MAX: usize = 120;
pub const SUMMARY_MAX: usize = 240;
const ID_MAX: usize = 64;
/// Characters of the title kept in a new id.
const SLUG_MAX: usize = 40;

/// ~/artifacts (OS_ARTIFACTS when set), the same rule as os-mcp and the shell.
pub fn artifacts_root() -> PathBuf {
    std::env::var_os("OS_ARTIFACTS").map(PathBuf::from).unwrap_or_else(|| home().join("artifacts"))
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A document's facts (meta.json).
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub created: u64,
    pub updated: u64,
    pub pinned: bool,
    /// The newest version (1 and up); every version from 1 is kept.
    pub versions: u32,
    pub summary: String,
}

impl Meta {
    fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "kind": self.kind,
            "created": self.created,
            "updated": self.updated,
            "pinned": self.pinned,
            "versions": self.versions,
            "summary": self.summary,
        })
    }

    fn from_json(id: &str, v: &Value) -> Option<Meta> {
        let versions = v["versions"].as_u64().filter(|n| *n >= 1 && *n <= u32::MAX as u64)? as u32;
        Some(Meta {
            id: id.to_string(),
            title: one_line(v["title"].as_str().unwrap_or(id), TITLE_MAX),
            kind: v["kind"].as_str().filter(|k| KINDS.contains(k)).unwrap_or("markdown").to_string(),
            created: v["created"].as_u64().unwrap_or(0),
            updated: v["updated"].as_u64().unwrap_or(0),
            pinned: v["pinned"].as_bool().unwrap_or(false),
            versions,
            summary: one_line(v["summary"].as_str().unwrap_or(""), SUMMARY_MAX),
        })
    }

    /// The file extension of the kind's versions.
    pub fn ext(&self) -> &'static str {
        "md"
    }
}

/// An id that is safe as one folder name: 1-64 of `a-z`, `0-9`, `-`, not starting with `-`.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= ID_MAX && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// One line of at most `n` characters, control characters and runs of spaces out.
pub fn one_line(text: &str, n: usize) -> String {
    let line = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if line.chars().count() > n {
        format!("{}…", line.chars().take(n.saturating_sub(1)).collect::<String>())
    } else {
        line
    }
}

/// A readable id from a title: lowercase ASCII words joined by dashes (Turkish letters folded), "doc"
/// when nothing is left.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in title.chars() {
        let c = match c {
            'ç' | 'Ç' => 'c',
            'ğ' | 'Ğ' => 'g',
            'ı' | 'I' | 'İ' | 'i' => 'i',
            'ö' | 'Ö' => 'o',
            'ş' | 'Ş' => 's',
            'ü' | 'Ü' => 'u',
            c => c.to_ascii_lowercase(),
        };
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
            if out.len() >= SLUG_MAX {
                break;
            }
        } else {
            dash = true;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "doc".into() } else { out }
}

/// Pinned first, then the most recently updated, then by id (stable for equal times).
pub fn ordered(list: &mut [Meta]) {
    list.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.cmp(&a.updated)).then(a.id.cmp(&b.id)));
}

/// Whether a document matches a typed filter: every word of the query is in its title, summary or id.
/// `lower` lowercases for the UI language (Turkish dotted and dotless i).
pub fn matches(meta: &Meta, query: &str, lower: impl Fn(&str) -> String) -> bool {
    let hay = lower(&format!("{} {} {}", meta.title, meta.summary, meta.id));
    lower(query).split_whitespace().all(|w| hay.contains(w))
}

/// Applies exact find/replace edits in order: each `find` must occur exactly once in the text as it
/// stands then (so an edit never lands in the wrong place).
pub fn apply_edits(text: &str, edits: &[(String, String)]) -> Result<String, String> {
    if edits.is_empty() {
        return Err("patch: give at least one {find, replace} edit".into());
    }
    let mut out = text.to_string();
    for (i, (find, replace)) in edits.iter().enumerate() {
        if find.is_empty() {
            return Err(format!("patch[{i}].find is empty"));
        }
        match out.matches(find.as_str()).count() {
            0 => return Err(format!("patch[{i}].find is not in the document (read it with artifact_read first)")),
            1 => out = out.replacen(find.as_str(), replace, 1),
            n => return Err(format!("patch[{i}].find occurs {n} times; include more surrounding text so it is unique")),
        }
    }
    Ok(out)
}

/// Checks a body before it is stored.
pub fn body_ok(body: &str) -> Result<(), String> {
    if body.trim().is_empty() {
        return Err("the document is empty".into());
    }
    if body.len() > MAX_BYTES {
        return Err(format!("the document is {} KB; at most {} KB", body.len() / 1024, MAX_BYTES / 1024));
    }
    Ok(())
}

/// The documents in one docs folder.
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    /// ~/artifacts/docs.
    pub fn open_default() -> Store {
        Store::new(artifacts_root().join(RESERVED))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder of document `id`, after checking the id; a folder (or the docs folder) that is a
    /// symbolic link is refused.
    pub fn dir(&self, id: &str) -> Result<PathBuf, String> {
        if !id_ok(id) {
            return Err(format!("\"{}\" is not a document id (lowercase letters, digits and dashes)", one_line(id, 70)));
        }
        let dir = self.root.join(id);
        for p in [&self.root, &dir] {
            if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{} is a link; documents live only in the docs folder", p.display()));
            }
        }
        Ok(dir)
    }

    pub fn meta_path(&self, id: &str) -> Result<PathBuf, String> {
        Ok(self.dir(id)?.join("meta.json"))
    }

    pub fn version_path(&self, id: &str, version: u32) -> Result<PathBuf, String> {
        if version == 0 {
            return Err("versions start at 1".into());
        }
        Ok(self.dir(id)?.join(format!("v{version}.md")))
    }

    pub fn meta(&self, id: &str) -> Result<Meta, String> {
        let path = self.meta_path(id)?;
        let text = std::fs::read_to_string(&path).map_err(|_| format!("no document with id {id} (artifact_list shows them)"))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{id}: meta.json: {e}"))?;
        Meta::from_json(id, &v).ok_or_else(|| format!("{id}: meta.json has no versions"))
    }

    /// Every document, pinned first, then newest.
    pub fn list(&self) -> Vec<Meta> {
        if std::fs::symlink_metadata(&self.root).is_ok_and(|m| m.file_type().is_symlink()) {
            return Vec::new();
        }
        let mut out: Vec<Meta> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_str()?.to_string();
                e.file_type().ok().filter(|t| t.is_dir())?;
                self.meta(&id).ok()
            })
            .collect();
        ordered(&mut out);
        out
    }

    /// A new document at version 1; its id comes from the title (made unique with -2, -3, ...).
    pub fn create(&self, title: &str, body: &str, summary: &str, now: u64) -> Result<Meta, String> {
        let title = one_line(title, TITLE_MAX);
        if title.is_empty() {
            return Err("give the document a title".into());
        }
        body_ok(body)?;
        let base = slug(&title);
        let mut id = base.clone();
        let mut n = 2;
        while self.dir(&id)?.exists() {
            id = format!("{}-{n}", base.chars().take(ID_MAX - 6).collect::<String>());
            n += 1;
        }
        let dir = self.dir(&id)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let meta = Meta { id: id.clone(), title, kind: "markdown".into(), created: now, updated: now, pinned: false, versions: 1, summary: one_line(summary, SUMMARY_MAX) };
        write_new(&self.version_path(&id, 1)?, body)?;
        self.write_meta(&meta)?;
        Ok(meta)
    }

    /// The document at a fixed `id` (a job's scroll): created with `title` the first time, a new
    /// version after that. Returns the meta and whether anything changed.
    pub fn put(&self, id: &str, title: &str, body: &str, summary: &str, now: u64) -> Result<(Meta, bool), String> {
        if self.dir(id)?.join("meta.json").exists() {
            return self.update(id, body, now);
        }
        let title = one_line(title, TITLE_MAX);
        if title.is_empty() {
            return Err("give the document a title".into());
        }
        body_ok(body)?;
        let dir = self.dir(id)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let meta = Meta { id: id.to_string(), title, kind: "markdown".into(), created: now, updated: now, pinned: false, versions: 1, summary: one_line(summary, SUMMARY_MAX) };
        write_new(&self.version_path(id, 1)?, body)?;
        self.write_meta(&meta)?;
        Ok((meta, true))
    }

    /// A new version of `id` with `body`. Returns the meta and whether anything changed (the same text
    /// again makes no version).
    pub fn update(&self, id: &str, body: &str, now: u64) -> Result<(Meta, bool), String> {
        body_ok(body)?;
        let mut meta = self.meta(id)?;
        let (_, _, current) = self.read(id, None)?;
        if current == body {
            return Ok((meta, false));
        }
        let next = meta.versions + 1;
        write_new(&self.version_path(id, next)?, body)?;
        meta.versions = next;
        meta.updated = now.max(meta.updated);
        self.write_meta(&meta)?;
        Ok((meta, true))
    }

    /// A version's text (the newest when `version` is None): (meta, version, text).
    pub fn read(&self, id: &str, version: Option<u32>) -> Result<(Meta, u32, String), String> {
        let meta = self.meta(id)?;
        let v = version.unwrap_or(meta.versions);
        if v == 0 || v > meta.versions {
            return Err(format!("{id} has versions 1 to {}", meta.versions));
        }
        let text = std::fs::read_to_string(self.version_path(id, v)?).map_err(|e| format!("{id} v{v}: {e}"))?;
        Ok((meta, v, text))
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<Meta, String> {
        let mut meta = self.meta(id)?;
        meta.pinned = pinned;
        self.write_meta(&meta)?;
        Ok(meta)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Meta, String> {
        let title = one_line(title, TITLE_MAX);
        if title.is_empty() {
            return Err("give the document a title".into());
        }
        let mut meta = self.meta(id)?;
        meta.title = title;
        self.write_meta(&meta)?;
        Ok(meta)
    }

    fn write_meta(&self, meta: &Meta) -> Result<(), String> {
        let path = self.meta_path(&meta.id)?;
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        let text = serde_json::to_string_pretty(&meta.to_json()).unwrap_or_default();
        // fsync before the rename: after a power loss meta.json is the old one or the new one, never empty.
        let synced = std::fs::File::create(&tmp).and_then(|mut f| {
            use std::io::Write;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        });
        synced.and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
    }
}

/// Writes a file that must not exist yet (a version is never overwritten).
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Synced before meta.json names it.
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-docs-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn versions_grow_and_every_one_is_kept() {
        let root = temp("versions");
        let s = Store::new(root.join("docs"));
        let m = s.create("Trip plan: İzmir", "# Plan\n\none", "plan my trip", 100).unwrap();
        assert_eq!((m.id.as_str(), m.versions, m.created, m.updated), ("trip-plan-izmir", 1, 100, 100));
        let (m2, changed) = s.update(&m.id, "# Plan\n\ntwo", 200).unwrap();
        assert!(changed);
        assert_eq!((m2.versions, m2.created, m2.updated), (2, 100, 200));
        // The same text again is no new version.
        let (m3, changed) = s.update(&m.id, "# Plan\n\ntwo", 300).unwrap();
        assert!(!changed);
        assert_eq!(m3.versions, 2);
        assert_eq!(s.read(&m.id, Some(1)).unwrap().2, "# Plan\n\none");
        assert_eq!(s.read(&m.id, None).unwrap().1, 2);
        assert!(s.read(&m.id, Some(3)).is_err());
        assert!(s.read(&m.id, Some(0)).is_err());
        assert!(root.join("docs/trip-plan-izmir/v1.md").is_file() && root.join("docs/trip-plan-izmir/v2.md").is_file());
        // A second document with the same title gets its own id.
        assert_eq!(s.create("Trip plan: İzmir", "x", "", 150).unwrap().id, "trip-plan-izmir-2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fixed_id_is_made_once_then_versioned() {
        let root = temp("put");
        let s = Store::new(root.join("docs"));
        let (m, made) = s.put("job-morning-brief", "Morning brief", "day one", "", 10).unwrap();
        assert!(made && m.versions == 1 && m.title == "Morning brief");
        let (m, changed) = s.put("job-morning-brief", "ignored", "day two", "", 20).unwrap();
        assert!(changed && m.versions == 2 && m.title == "Morning brief");
        assert!(s.put("../x", "T", "b", "", 1).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pinned_first_then_newest() {
        let root = temp("order");
        let s = Store::new(root.join("docs"));
        let a = s.create("Alpha", "a", "", 10).unwrap();
        let b = s.create("Beta", "b", "", 20).unwrap();
        let c = s.create("Gamma", "c", "", 30).unwrap();
        assert_eq!(s.list().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gamma", "beta", "alpha"]);
        s.set_pinned(&a.id, true).unwrap();
        s.update(&b.id, "b2", 40).unwrap();
        assert_eq!(s.list().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["alpha", "beta", "gamma"]);
        s.rename(&c.id, "  Gamma\nray  ").unwrap();
        assert_eq!(s.meta(&c.id).unwrap().title, "Gamma ray");
        assert!(s.rename(&c.id, " ").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ids_cannot_leave_the_docs_folder() {
        for bad in ["", "..", ".", "../x", "a/b", "a\\b", "/etc", "A", "a.b", "-a", "ab c", &"a".repeat(65), "~", "a\0b"] {
            assert!(!id_ok(bad), "{bad:?}");
        }
        for good in ["a", "trip-plan", "x9", &"a".repeat(64)] {
            assert!(id_ok(good), "{good:?}");
        }
        let root = temp("paths");
        let s = Store::new(root.join("docs"));
        assert!(s.dir("../../etc").is_err());
        assert!(s.read("../secret", None).is_err());
        assert!(s.update("..", "x", 1).is_err());
        assert!(s.version_path("ok", 0).is_err());
        assert!(s.set_pinned("a/b", true).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn linked_folders_are_refused() {
        let root = temp("links");
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("meta.json"), r#"{"title":"x","versions":1}"#).unwrap();
        std::fs::write(outside.join("v1.md"), "secret").unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("docs/evil")).unwrap();
        let s = Store::new(root.join("docs"));
        assert!(s.read("evil", None).is_err());
        assert!(s.update("evil", "y", 1).is_err());
        assert!(s.list().is_empty());
        // A docs folder that is itself a link.
        std::os::unix::fs::symlink(&outside, root.join("docs2")).unwrap();
        let s2 = Store::new(root.join("docs2"));
        assert!(s2.create("New", "x", "", 1).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bodies_and_titles_are_checked() {
        let root = temp("checks");
        let s = Store::new(root.join("docs"));
        assert!(s.create("", "x", "", 1).is_err());
        assert!(s.create("T", "  \n ", "", 1).is_err());
        assert!(s.create("T", &"x".repeat(MAX_BYTES + 1), "", 1).is_err());
        assert_eq!(slug("!!!"), "doc");
        assert_eq!(slug("Şu Çok Güzel Öğün"), "su-cok-guzel-ogun");
        assert!(id_ok(&slug(&"word ".repeat(40))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn edits_land_once_or_not_at_all() {
        let e = |f: &str, r: &str| vec![(f.to_string(), r.to_string())];
        assert_eq!(apply_edits("a b c", &e("b", "B")).unwrap(), "a B c");
        assert!(apply_edits("a b b", &e("b", "B")).unwrap_err().contains("2 times"));
        assert!(apply_edits("a", &e("z", "Z")).is_err());
        assert!(apply_edits("a", &e("", "Z")).is_err());
        assert!(apply_edits("a", &[]).is_err());
        let two = vec![("a".to_string(), "x".to_string()), ("x b".to_string(), "y".to_string())];
        assert_eq!(apply_edits("a b", &two).unwrap(), "y");
    }

    #[test]
    fn filter_matches_every_word() {
        let m = Meta { id: "trip".into(), title: "Trip plan".into(), kind: "markdown".into(), created: 0, updated: 0, pinned: false, versions: 1, summary: "İzmir weekend".into() };
        let low = |s: &str| s.to_lowercase();
        assert!(matches(&m, "", low));
        assert!(matches(&m, "plan  trip", low));
        assert!(matches(&m, "WEEKEND", low));
        assert!(!matches(&m, "plan paris", low));
    }
}

//! The section files: `/etc/os/settings.d/*.toml` (system) and `~/.config/os/settings.d/*.toml` (the
//! user's and the agent's), TOML <-> JSON, the user's reviews and the agent's add / remove.
//!
//! A review is `"settings_reviewed": {"<id>": "<sha256 of the file>"}` in ~/.config/os/settings.json.
//! Only Settings writes it (os-protect keeps the agent's file tools out of that file), so a section
//! the agent adds or changes stays inert (no command runs, nothing is read or written) until the user
//! has looked at what it touches and pressed ENABLE.
use crate::backend::{json_to_toml_value, toml_item_to_json};
use crate::{parse, Env, Ext, Origin};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const SYSTEM_DIR: &str = "/etc/os/settings.d";
pub const REVIEWED_KEY: &str = "settings_reviewed";
const MAX_FILE: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct Dirs {
    pub system: PathBuf,
    pub user: PathBuf,
}

impl Dirs {
    /// The two folders. OS_SETTINGS_SYSTEM_D replaces the system folder (headless test cages only).
    pub fn current(home: &Path) -> Dirs {
        let system = std::env::var_os("OS_SETTINGS_SYSTEM_D").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(SYSTEM_DIR));
        Dirs { system, user: home.join(".config/os/settings.d") }
    }
}

/// One file as found: its section or what is wrong with it.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// The file name without .toml.
    pub id: String,
    pub file: PathBuf,
    pub system: bool,
    pub digest: String,
    pub ext: Result<Ext, Vec<String>>,
}

impl Loaded {
    /// The user has not (yet) enabled this version of the file.
    pub fn needs_review(&self, settings: &Value) -> bool {
        !self.system && settings[REVIEWED_KEY][&self.id].as_str() != Some(self.digest.as_str())
    }

    pub fn origin(&self) -> Origin {
        match &self.ext {
            Ok(x) => x.origin,
            Err(_) if self.system => Origin::System,
            Err(_) => Origin::User,
        }
    }
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_toml(text: &str) -> Result<Value, String> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| format!("not valid TOML: {}", e.message().trim()))?;
    Ok(toml_item_to_json(doc.as_item()).unwrap_or(Value::Null))
}

/// The TOML of a section, fields in a readable order, rows as [[rows]] tables.
pub fn to_toml(v: &Value, header: &str) -> String {
    let mut doc = toml_edit::DocumentMut::new();
    let order = |m: &serde_json::Map<String, Value>, first: &[&str]| -> Vec<(String, Value)> {
        let mut keys: Vec<&String> = m.keys().collect();
        keys.sort_by_key(|k| first.iter().position(|f| f == k).unwrap_or(usize::MAX));
        keys.into_iter().map(|k| (k.clone(), m[k].clone())).collect()
    };
    if let Some(m) = v.as_object() {
        for (k, val) in order(m, &["id", "title", "icon", "group", "words", "by"]) {
            if k == "rows" {
                continue;
            }
            doc.insert(&k, toml_edit::Item::Value(json_to_toml_value(&val)));
        }
        let mut rows = toml_edit::ArrayOfTables::new();
        for r in m.get("rows").and_then(Value::as_array).into_iter().flatten() {
            let mut t = toml_edit::Table::new();
            for (k, val) in r.as_object().map(|m| order(m, &crate::ROW_KEYS)).unwrap_or_default() {
                if !val.is_null() {
                    t.insert(&k, toml_edit::Item::Value(json_to_toml_value(&val)));
                }
            }
            rows.push(t);
        }
        doc.insert("rows", toml_edit::Item::ArrayOfTables(rows));
    }
    let body = doc.to_string();
    let head: String = header.lines().map(|l| format!("# {l}\n")).collect();
    format!("{head}{body}")
}

fn toml_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    out.sort();
    out
}

fn load_one(file: &Path, system: bool, env: &Env) -> Loaded {
    let id = file.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let bytes = match std::fs::metadata(file) {
        Ok(m) if m.len() > MAX_FILE => Err(format!("file: larger than {} KB", MAX_FILE / 1024)),
        Ok(m) if !m.is_file() => Err("file: not a regular file".to_string()),
        Ok(_) => std::fs::read(file).map_err(|e| format!("file: {e}")),
        Err(e) => Err(format!("file: {e}")),
    };
    let digest = bytes.as_deref().map(digest).unwrap_or_default();
    let ext = bytes
        .map_err(|e| vec![e])
        .and_then(|b| String::from_utf8(b).map_err(|_| vec!["file: not UTF-8 text".to_string()]))
        .and_then(|t| parse_toml(&t).map_err(|e| vec![e]))
        .and_then(|v| {
            let x = parse(&v, system, env)?;
            if x.id != id {
                return Err(vec![format!("id: \"{}\" must match the file name ({id}.toml)", x.id)]);
            }
            Ok(x)
        });
    Loaded { id, file: file.to_path_buf(), system, digest, ext }
}

/// Every section file, system first; a user file may not take a system section's id.
pub fn load(dirs: &Dirs, env: &Env) -> Vec<Loaded> {
    let mut out: Vec<Loaded> = toml_files(&dirs.system).iter().map(|f| load_one(f, true, env)).collect();
    for f in toml_files(&dirs.user) {
        let mut l = load_one(&f, false, env);
        if out.iter().any(|s| s.system && s.id == l.id) {
            l.ext = Err(vec![format!("id: \"{}\" is a system section; pick another id", l.id)]);
        }
        out.push(l);
    }
    out
}

/// Changes to either folder (names, sizes, times): Settings reloads when this differs.
pub fn signature(dirs: &Dirs) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    [&dirs.system, &dirs.user]
        .into_iter()
        .flat_map(|d| toml_files(d))
        .map(|p| {
            let m = std::fs::metadata(&p).ok();
            let (len, t) = (m.as_ref().map_or(0, |m| m.len()), m.and_then(|m| m.modified().ok()));
            (p, len, t)
        })
        .collect()
}

/// Moves a file into the attic (~/attic/<secs>-<name>/ with a manifest), as os-rules does.
pub fn to_attic(home: &Path, path: &Path, reason: &str) -> Result<PathBuf, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("no file name")?;
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let attic = home.join("attic");
    let mut entry = attic.join(format!("{secs}-settings-{name}"));
    let mut n = 2;
    while entry.exists() {
        entry = attic.join(format!("{secs}-settings-{name}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
    if let Err(e) = std::fs::rename(path, entry.join(&name)) {
        let _ = std::fs::remove_dir(&entry);
        return Err(format!("{}: {e}", path.display()));
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": secs });
    std::fs::write(entry.join(".attic.json"), manifest.to_string()).map_err(|e| e.to_string())?;
    Ok(entry)
}

/// Saves a section the agent made: validated, marked `by = "agent"`, written to the user's folder.
/// It stays inert until the user enables it in Settings. An existing file is replaced only with
/// `replace` (the old one goes to the attic).
pub fn add(dirs: &Dirs, env: &Env, section: &Value, replace: bool, stamp: &str) -> Result<(PathBuf, Ext), Vec<String>> {
    let mut v = section.clone();
    let Some(m) = v.as_object_mut() else { return Err(vec!["section: an object with id, title and rows".into()]) };
    m.insert("by".into(), json!("agent"));
    let x = parse(&v, false, env)?;
    if toml_files(&dirs.system).iter().any(|f| f.file_stem().is_some_and(|s| s == x.id.as_str())) {
        return Err(vec![format!("id: \"{}\" is a system section; pick another id", x.id)]);
    }
    let file = dirs.user.join(format!("{}.toml", x.id));
    if file.exists() {
        if !replace {
            return Err(vec![format!("id: a section \"{}\" exists; pass replace: true to change it (the user reviews it again)", x.id)]);
        }
        to_attic(&env.home, &file, "settings section replaced").map_err(|e| vec![e])?;
    }
    let header = format!("Settings section made by the agent ({stamp}).\nIt does nothing until you enable it in Settings > Installed; any change needs a new review.");
    let text = to_toml(&v, &header);
    std::fs::create_dir_all(&dirs.user).map_err(|e| vec![format!("{}: {e}", dirs.user.display())])?;
    let tmp = file.with_extension("toml.os-tmp");
    std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| vec![format!("{}: {e}", file.display())])?;
    Ok((file, x))
}

/// Removes a section from the user's folder (to the attic). System sections cannot be removed.
pub fn remove(dirs: &Dirs, home: &Path, id: &str) -> Result<PathBuf, String> {
    if !crate::section_id_ok(id) {
        return Err(format!("no section \"{id}\""));
    }
    let file = dirs.user.join(format!("{id}.toml"));
    if !file.exists() {
        if dirs.system.join(format!("{id}.toml")).exists() {
            return Err(format!("\"{id}\" is a system section (/etc/os/settings.d); it cannot be removed"));
        }
        return Err(format!("no section \"{id}\" (settings_section_list shows them)"));
    }
    to_attic(home, &file, "settings section removed")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(tag: &str) -> (Tmp, Dirs, Env) {
        let root = std::env::temp_dir().join(format!("setext-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let dirs = Dirs { system: root.join("etc"), user: home.join(".config/os/settings.d") };
        std::fs::create_dir_all(&dirs.system).unwrap();
        (Tmp(root), dirs, Env { home, path: vec![PathBuf::from("/usr/bin")] })
    }

    fn section(id: &str) -> Value {
        json!({
            "id": id, "title": {"en": "Demo", "tr": "Deneme"}, "icon": "package",
            "rows": [
                {"key": "dark", "label": {"en": "Dark", "tr": "Koyu"}, "type": "toggle", "file": "~/.config/demo/c.toml", "field": "dark"},
                {"key": "mode", "label": "Mode", "type": "choice", "options": [{"value": "a", "label": {"en": "A"}}, "b"], "command": {"get": ["echo", "a"], "set": ["echo", "{value}"]}}
            ]
        })
    }

    #[test]
    fn add_round_trips_through_toml_and_needs_a_review() {
        let (_t, dirs, env) = setup("add");
        let (file, x) = add(&dirs, &env, &section("demo"), false, "2026-12-04").unwrap();
        assert_eq!(x.origin, Origin::Agent);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# Settings section made by the agent"), "{text}");
        assert!(text.contains("id = \"demo\"\ntitle = { en = \"Demo\", tr = \"Deneme\" }"), "{text}");
        assert!(text.contains("[[rows]]\nkey = \"dark\""), "{text}");
        let loaded = load(&dirs, &env);
        assert_eq!(loaded.len(), 1);
        let l = &loaded[0];
        assert_eq!(l.ext.as_ref().unwrap(), &x);
        assert!(l.needs_review(&json!({})));
        assert!(!l.needs_review(&json!({ REVIEWED_KEY: { "demo": l.digest } })));
        // A changed file needs a new review.
        std::fs::write(&file, text.replace("Dark", "Darker")).unwrap();
        let l2 = &load(&dirs, &env)[0];
        assert!(l2.needs_review(&json!({ REVIEWED_KEY: { "demo": l.digest } })));
        assert!(add(&dirs, &env, &section("demo"), false, "x").unwrap_err()[0].contains("replace: true"));
        assert!(add(&dirs, &env, &section("demo"), true, "x").is_ok());
        assert!(std::fs::read_dir(env.home.join("attic")).unwrap().count() == 1);
    }

    #[test]
    fn bad_files_are_errors_not_crashes() {
        let (_t, dirs, env) = setup("bad");
        std::fs::create_dir_all(&dirs.user).unwrap();
        std::fs::write(dirs.user.join("broken.toml"), "id = \"broken\"\ntitle = [").unwrap();
        std::fs::write(dirs.user.join("other.toml"), to_toml(&section("mismatch"), "")).unwrap();
        std::fs::write(dirs.system.join("sys.toml"), to_toml(&section("sys"), "")).unwrap();
        std::fs::write(dirs.user.join("sys.toml"), to_toml(&section("sys"), "")).unwrap();
        let l = load(&dirs, &env);
        let by = |id: &str, system: bool| l.iter().find(|x| x.id == id && x.system == system).unwrap();
        assert!(by("broken", false).ext.as_ref().unwrap_err()[0].starts_with("not valid TOML"));
        assert!(by("other", false).ext.as_ref().unwrap_err()[0].contains("must match the file name"));
        assert!(by("sys", true).ext.is_ok());
        assert!(!by("sys", true).needs_review(&json!({})));
        assert!(by("sys", false).ext.as_ref().unwrap_err()[0].contains("system section"));
        assert!(add(&dirs, &env, &section("sys"), true, "x").unwrap_err()[0].contains("system section"));
        assert!(remove(&dirs, &env.home, "sys").is_ok());
        assert!(remove(&dirs, &env.home, "sys").unwrap_err().contains("cannot be removed"));
        assert!(remove(&dirs, &env.home, "../x").is_err());
        let before = signature(&dirs);
        std::fs::write(dirs.user.join("new.toml"), "x").unwrap();
        assert_ne!(before, signature(&dirs));
    }

    #[test]
    fn the_shipped_sections_are_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/etc/os/settings.d");
        let dirs = Dirs { system: dir, user: PathBuf::from("/nonexistent") };
        let env = Env { home: PathBuf::from("/home/u"), path: vec![PathBuf::from("/usr/bin")] };
        let all = load(&dirs, &env);
        assert!(all.len() >= 3);
        for l in all {
            // This machine may lack an app (mpv, gsettings); nothing else may be wrong.
            if let Err(e) = &l.ext {
                assert!(e.iter().all(|m| m.contains("is not installed")), "{}: {e:?}", l.id);
            }
        }
    }

    #[test]
    fn invalid_sections_are_not_written() {
        let (_t, dirs, env) = setup("invalid");
        let mut s = section("demo");
        s["rows"][0]["file"] = json!("~/.bashrc");
        let e = add(&dirs, &env, &s, false, "x").unwrap_err();
        assert!(e[0].starts_with("rows[0].file"), "{e:?}");
        assert!(!dirs.user.join("demo.toml").exists());
    }
}

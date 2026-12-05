//! The scan places in the left column: "/" always, then the folders the user added. They are kept in
//! ~/.config/os/disk.json (`{"places": ["/home/me/Music"]}`), next to os-files' files.json.
//! Nothing else is listed unless the user adds it (the Add menu suggests the mounted filesystems).
use crate::fsops;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceError {
    Empty,
    Relative,
    Missing,
    NotFolder,
    /// "/" is always in the list.
    Root,
    Duplicate,
}

impl PlaceError {
    /// The i18n key of the message.
    pub fn key(&self) -> &'static str {
        match self {
            PlaceError::Empty => "e_empty",
            PlaceError::Relative => "e_relative",
            PlaceError::Missing => "e_missing",
            PlaceError::NotFolder => "e_not_dir",
            PlaceError::Root => "e_root",
            PlaceError::Duplicate => "e_dup",
        }
    }
}

/// The folders added by the user, in the order they were added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub folders: Vec<PathBuf>,
}

/// Where the list is kept.
pub fn file() -> PathBuf {
    fsops::home().join(".config/os/disk.json")
}

impl Places {
    pub fn load() -> Places {
        Places::load_from(&file())
    }

    /// Reads the list; a missing or broken file is an empty list, and entries that are not absolute
    /// paths or are repeated are dropped.
    pub fn load_from(file: &Path) -> Places {
        let v: Value = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let mut folders: Vec<PathBuf> = Vec::new();
        for p in v["places"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let p = PathBuf::from(p);
            if p.is_absolute() && p != Path::new("/") && !folders.contains(&p) {
                folders.push(p);
            }
        }
        Places { folders }
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&file())
    }

    pub fn save_to(&self, file: &Path) -> std::io::Result<()> {
        // Keep the keys this app does not know (the file may grow).
        let mut v: Value = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        v["places"] = json!(self.folders.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>());
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("json.part");
        std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default() + "\n")?;
        std::fs::rename(&tmp, file)
    }

    /// Every place in the column: "/" first, then the added folders.
    pub fn entries(&self) -> Vec<PathBuf> {
        std::iter::once(PathBuf::from("/")).chain(self.folders.iter().cloned()).collect()
    }

    pub fn has(&self, p: &Path) -> bool {
        p == Path::new("/") || self.folders.iter().any(|f| f == p)
    }

    /// Adds a folder typed or picked (`~` allowed). It must be an existing folder, listed once; the
    /// real path (symlinks resolved) is what is kept. Returns that path.
    pub fn add(&mut self, text: &str) -> Result<PathBuf, PlaceError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(PlaceError::Empty);
        }
        let p = fsops::expand_home(text);
        if !p.is_absolute() {
            return Err(PlaceError::Relative);
        }
        let real = std::fs::canonicalize(&p).map_err(|_| PlaceError::Missing)?;
        if !real.is_dir() {
            return Err(PlaceError::NotFolder);
        }
        if real == Path::new("/") {
            return Err(PlaceError::Root);
        }
        if self.folders.contains(&real) {
            return Err(PlaceError::Duplicate);
        }
        self.folders.push(real.clone());
        Ok(real)
    }

    /// Takes a folder off the list; false when it was not there ("/" cannot be removed).
    pub fn remove(&mut self, p: &Path) -> bool {
        let before = self.folders.len();
        self.folders.retain(|f| f != p);
        self.folders.len() != before
    }
}

/// Tab completion for a typed folder path: the folders that start with what follows the last slash.
/// One match completes it (with a slash), several complete their common start. None when nothing
/// more can be added.
pub fn complete(text: &str) -> Option<String> {
    let (dir_text, stem) = match text.rfind('/') {
        Some(i) => (&text[..=i], &text[i + 1..]),
        None if text == "~" => return Some("~/".into()),
        None => return None,
    };
    let dir = fsops::expand_home(dir_text);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false) || e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(stem) && (stem.starts_with('.') || !n.starts_with('.')))
        .collect();
    names.sort();
    let first = names.first()?.clone();
    let common = names.iter().fold(first.clone(), |acc, n| acc.chars().zip(n.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect());
    let done = if names.len() == 1 { format!("{common}/") } else { common };
    (done.len() > stem.len()).then(|| format!("{dir_text}{done}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let p = std::env::temp_dir().join(format!("os-disk-places-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Temp(std::fs::canonicalize(&p).unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn by_default_only_the_root_is_listed() {
        let p = Places::default();
        assert_eq!(p.entries(), vec![PathBuf::from("/")]);
        let t = Temp::new("default");
        assert_eq!(Places::load_from(&t.0.join("none.json")).entries(), vec![PathBuf::from("/")], "no file, no places");
        std::fs::write(t.0.join("bad.json"), "{ not json").unwrap();
        assert_eq!(Places::load_from(&t.0.join("bad.json")), Places::default());
    }

    #[test]
    fn folders_are_added_listed_once_and_removed() {
        let t = Temp::new("add");
        let (a, b) = (t.0.join("music"), t.0.join("games"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let mut p = Places::default();
        assert_eq!(p.add(a.to_str().unwrap()), Ok(a.clone()));
        assert_eq!(p.add(&format!("  {}/  ", a.display())), Err(PlaceError::Duplicate), "a trailing slash is the same folder");
        assert_eq!(p.add(b.to_str().unwrap()), Ok(b.clone()));
        assert_eq!(p.entries(), vec![PathBuf::from("/"), a.clone(), b.clone()]);
        assert!(p.has(&a) && p.has(Path::new("/")));
        assert!(p.remove(&a));
        assert!(!p.remove(&a), "already gone");
        assert!(!p.remove(Path::new("/")), "the root stays");
        assert_eq!(p.entries(), vec![PathBuf::from("/"), b]);
    }

    #[test]
    fn invalid_paths_are_refused_with_a_reason() {
        let t = Temp::new("invalid");
        std::fs::write(t.0.join("file.txt"), "x").unwrap();
        let mut p = Places::default();
        assert_eq!(p.add("   "), Err(PlaceError::Empty));
        assert_eq!(p.add("music"), Err(PlaceError::Relative));
        assert_eq!(p.add(t.0.join("nowhere").to_str().unwrap()), Err(PlaceError::Missing));
        assert_eq!(p.add(t.0.join("file.txt").to_str().unwrap()), Err(PlaceError::NotFolder));
        assert_eq!(p.add("/"), Err(PlaceError::Root));
        assert_eq!(p.add("/../.."), Err(PlaceError::Root), "resolved first");
        assert!(p.folders.is_empty());
    }

    #[test]
    fn a_symlink_is_kept_as_the_folder_it_points_to() {
        let t = Temp::new("link");
        std::fs::create_dir_all(t.0.join("real")).unwrap();
        std::os::unix::fs::symlink(t.0.join("real"), t.0.join("alias")).unwrap();
        let mut p = Places::default();
        assert_eq!(p.add(t.0.join("alias").to_str().unwrap()), Ok(t.0.join("real")));
        assert_eq!(p.add(t.0.join("real").to_str().unwrap()), Err(PlaceError::Duplicate));
    }

    #[test]
    fn the_list_survives_a_restart() {
        let t = Temp::new("persist");
        let file = t.0.join("config/os/disk.json");
        let a = t.0.join("a");
        std::fs::create_dir_all(&a).unwrap();
        let mut p = Places::default();
        p.add(a.to_str().unwrap()).unwrap();
        p.save_to(&file).unwrap();
        assert_eq!(Places::load_from(&file), p);
        // Other keys in the file are kept, broken entries dropped, and removal is saved too.
        std::fs::write(&file, format!("{{\"other\": 1, \"places\": [\"{}\", \"relative\", 5, \"{}\", \"/\"]}}", a.display(), a.display())).unwrap();
        let mut q = Places::load_from(&file);
        assert_eq!(q.folders, vec![a.clone()]);
        q.remove(&a);
        q.save_to(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"other\"") && Places::load_from(&file).folders.is_empty());
    }

    #[test]
    fn tab_completes_folders() {
        let t = Temp::new("complete");
        for d in ["Music", "Movies", "Documents", ".hidden"] {
            std::fs::create_dir_all(t.0.join(d)).unwrap();
        }
        std::fs::write(t.0.join("Mix.txt"), "x").unwrap();
        let base = format!("{}/", t.0.display());
        assert_eq!(complete(&format!("{base}Mus")), Some(format!("{base}Music/")));
        assert_eq!(complete(&format!("{base}M")), None, "two folders share only the M: nothing to add");
        assert_eq!(complete(&format!("{base}Mo")), Some(format!("{base}Movies/")));
        assert_eq!(complete(&format!("{base}Mi")), None, "a file is not a folder");
        assert_eq!(complete(&format!("{base}.h")), Some(format!("{base}.hidden/")));
        assert_eq!(complete(&format!("{base}Q")), None);
        assert_eq!(complete("~"), Some("~/".into()));
    }
}

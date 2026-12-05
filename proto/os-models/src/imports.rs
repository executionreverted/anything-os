//! The models this app made from a GGUF file. Nothing in the engine tells an import from a pulled
//! model, and pulling an import fails ("no such model"), so each import is remembered here with its
//! file: such a model offers "Re-import from file" instead of an update. Copies and renames carry
//! the record along; a delete drops it. Kept in the app's state folder.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where an imported model came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub file: String,
    pub system: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imports {
    map: BTreeMap<String, Record>,
}

/// The name as the engine lists it: "tiny" is "tiny:latest".
pub fn full_name(name: &str) -> String {
    let path_end = name.rfind('/').map_or(0, |i| i + 1);
    if name[path_end..].contains(':') {
        name.to_string()
    } else {
        format!("{name}:latest")
    }
}

impl Imports {
    pub fn get(&self, name: &str) -> Option<&Record> {
        self.map.get(&full_name(name))
    }

    pub fn is_import(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn add(&mut self, name: &str, file: &str, system: &str) {
        self.map.insert(full_name(name), Record { file: file.to_string(), system: system.to_string() });
    }

    /// A copy is made from the same file.
    pub fn copy(&mut self, from: &str, to: &str) -> bool {
        match self.get(from).cloned() {
            Some(r) => {
                self.map.insert(full_name(to), r);
                true
            }
            None => false,
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        match self.map.remove(&full_name(from)) {
            Some(r) => {
                self.map.insert(full_name(to), r);
                true
            }
            None => false,
        }
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.map.remove(&full_name(name)).is_some()
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.map.iter().map(|(k, r)| (k.clone(), json!({ "file": r.file, "system": r.system }))).collect())
    }

    pub fn from_json(v: &Value) -> Imports {
        let map = v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| crate::names::model_ok(k))
            .filter_map(|(k, r)| {
                let file = r["file"].as_str()?.to_string();
                Some((full_name(k), Record { file, system: r["system"].as_str().unwrap_or("").to_string() }))
            })
            .collect();
        Imports { map }
    }
}

pub fn state_path() -> PathBuf {
    crate::downloads::state_path().with_file_name("models-imports.json")
}

pub fn load(path: &Path) -> Imports {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| Imports::from_json(&v)).unwrap_or_default()
}

/// Writes the records (none: the file goes).
pub fn save(path: &Path, i: &Imports) {
    if i.map.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, i.to_json().to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_kept_as_listed() {
        assert_eq!(full_name("tiny"), "tiny:latest");
        assert_eq!(full_name("tiny:q8_0"), "tiny:q8_0");
        assert_eq!(full_name("me/tiny"), "me/tiny:latest");
        assert_eq!(full_name("hf.co/a/b:Q4_K_M"), "hf.co/a/b:Q4_K_M");
    }

    #[test]
    fn records_follow_copies_renames_and_deletes() {
        let mut i = Imports::default();
        i.add("tiny", "/m/tiny.gguf", "Be brief.");
        assert!(i.is_import("tiny:latest"));
        assert!(!i.is_import("qwen3:8b"));
        assert!(i.copy("tiny:latest", "tiny2"));
        assert!(!i.copy("qwen3:8b", "q2"));
        assert!(i.rename("tiny", "small:v1"));
        assert!(!i.is_import("tiny"));
        assert_eq!(i.get("small:v1").map(|r| r.file.as_str()), Some("/m/tiny.gguf"));
        assert_eq!(i.get("tiny2").map(|r| r.system.as_str()), Some("Be brief."));
        assert!(i.remove("tiny2:latest"));
        assert!(!i.remove("tiny2"));

        // Round trip through the file; bad names in the file are dropped.
        let d = std::env::temp_dir().join(format!("os-models-imports-{}", std::process::id()));
        let p = d.join("imports.json");
        save(&p, &i);
        assert_eq!(load(&p), i);
        let mut v = i.to_json();
        v["bad name"] = json!({ "file": "/x.gguf" });
        assert_eq!(Imports::from_json(&v), i);
        save(&p, &Imports::default());
        assert!(!p.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}

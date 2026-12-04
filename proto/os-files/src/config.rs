//! Persisted view state in ~/.config/os/files.json: hidden files, the preview pane, and the view
//! and sort of every folder the user changed (other folders use the defaults).
use crate::fsops::{self, SortKey};
use crate::panel::PANEL_W;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    List,
    Grid,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FolderView {
    pub view: View,
    pub sort: SortKey,
    pub desc: bool,
}

impl Default for FolderView {
    fn default() -> Self {
        FolderView { view: View::List, sort: SortKey::Name, desc: false }
    }
}

pub struct Prefs {
    pub hidden: bool,
    pub preview: bool,
    /// The preview pane's width in px (clamped to the window when drawn).
    pub preview_w: f32,
    folders: HashMap<String, FolderView>,
}

fn file() -> PathBuf {
    fsops::home().join(".config/os/files.json")
}

impl Prefs {
    pub fn load() -> Prefs {
        let v: Value = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Prefs::from_value(&v)
    }

    fn from_value(v: &Value) -> Prefs {
        let folders = v["folders"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, f)| {
                        let view = if f["view"] == "grid" { View::Grid } else { View::List };
                        (k.clone(), FolderView { view, sort: SortKey::parse(f["sort"].as_str().unwrap_or("")), desc: f["desc"].as_bool().unwrap_or(false) })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let preview_w = v["preview_w"].as_f64().map(|w| w as f32).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(PANEL_W);
        Prefs { hidden: v["hidden"].as_bool().unwrap_or(false), preview: v["preview"].as_bool().unwrap_or(false), preview_w, folders }
    }

    /// The view of `key` (a folder path, or "recent" / "trash" / "search").
    pub fn folder(&self, key: &str) -> FolderView {
        self.folders.get(key).copied().unwrap_or_else(|| match key {
            // Newest first where time is the point.
            "recent" | "trash" => FolderView { sort: SortKey::Modified, desc: true, ..Default::default() },
            _ => FolderView::default(),
        })
    }

    pub fn set_folder(&mut self, key: &str, fv: FolderView) {
        self.folders.insert(key.to_string(), fv);
        self.save();
    }

    fn to_value(&self) -> Value {
        let folders: serde_json::Map<String, Value> = self
            .folders
            .iter()
            .map(|(k, f)| (k.clone(), json!({ "view": if f.view == View::Grid { "grid" } else { "list" }, "sort": f.sort.as_str(), "desc": f.desc })))
            .collect();
        json!({ "hidden": self.hidden, "preview": self.preview, "preview_w": self.preview_w.round(), "folders": folders })
    }

    pub fn save(&self) {
        let v = self.to_value();
        let path = file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Written beside and renamed, so a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, v.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_width_round_trips_and_defaults() {
        let mut p = Prefs::from_value(&Value::Null);
        assert_eq!(p.preview_w, PANEL_W);
        p.preview_w = 412.4;
        let back = Prefs::from_value(&p.to_value());
        assert_eq!(back.preview_w, 412.0);
        // Garbage falls back to the default.
        for bad in [json!({ "preview_w": "wide" }), json!({ "preview_w": -5 }), json!({ "preview_w": 0 })] {
            assert_eq!(Prefs::from_value(&bad).preview_w, PANEL_W);
        }
    }
}

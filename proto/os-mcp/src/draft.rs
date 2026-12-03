//! Live generation: while render_ui works on a new tile (probing its source, checking it), the shell
//! shows the tile being written. `<artifacts>/.building/<id>.json` holds `{id, title, size, spec}` as
//! soon as the arguments parse (a recipe is expanded without data: its layout, not its values). It is
//! removed once view.json is written, or replaced by `{id, failed}` when the tile is refused, so the
//! shell can dissolve its placeholder with the reason (the shell removes that one).
use crate::artifact::{self, writable_id};
use crate::paths::artifacts_dir;
use crate::recipes;
use crate::registry::{arg, opt};
use serde_json::{json, Value};
use std::path::PathBuf;

/// The draft of one render_ui call; None when there is nothing to draw (an update of an existing
/// tile, or arguments too broken to place anything).
pub struct Draft {
    path: PathBuf,
    id: String,
}

fn dir() -> PathBuf {
    artifacts_dir().join(".building")
}

/// What the shell can draw before the tile is checked: its id, title, size and layout.
fn sketch(args: &Value, id: &str) -> Option<Value> {
    let mut size = match arg(args, "size") {
        "" => "2x1".to_string(),
        s => s.to_string(),
    };
    let spec = match (arg(args, "recipe"), opt(args, "spec")) {
        ("", Some(spec)) if spec.is_object() => spec.clone(),
        ("", _) => return None,
        (name, _) => {
            let r = recipes::find(name).ok()?;
            let has_source = opt(args, "source").is_some() || r.default_source(args).is_some();
            let e = recipes::expand(r, args, has_source, None).ok()?;
            size = e.size;
            e.spec
        }
    };
    let title = args.get("title").and_then(Value::as_str).unwrap_or(id);
    Some(json!({ "id": id, "title": title, "size": size, "spec": spec }))
}

impl Draft {
    /// Writes the draft of a new tile (best effort: the tile itself never depends on it).
    pub fn begin(args: &Value, id: &str) -> Option<Draft> {
        if writable_id(id).is_err() || artifact::read_view(id).is_some() {
            return None;
        }
        let draft = Draft { path: dir().join(format!("{id}.json")), id: id.to_string() };
        draft.write(args);
        Some(draft)
    }

    fn write(&self, args: &Value) {
        if let Some(v) = sketch(args, &self.id) {
            let _ = crate::fsops::write_json(&self.path, &v);
        }
    }

    /// The call is over: a placed tile's draft goes; a refused one says why, in its first line.
    pub fn end(self, result: &Result<impl Sized, String>) {
        match result {
            Ok(_) => {
                let _ = std::fs::remove_file(&self.path);
            }
            Err(why) => {
                let reason = why.lines().map(str::trim).find(|l| !l.is_empty() && !l.ends_with(':')).unwrap_or(why.as_str());
                let _ = crate::fsops::write_json(&self.path, &json!({ "id": self.id, "failed": reason }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_sketches_the_tile_and_ends_with_the_call() {
        // A draft in its own folder (not OS_ARTIFACTS: other tests set that concurrently).
        let tmp = std::env::temp_dir().join(format!("os-mcp-draft-{}", std::process::id()));
        let path = tmp.join("notes.json");
        let args = json!({ "id": "notes", "title": "Notes", "size": "2x2", "spec": { "type": "Text", "props": { "text": "hi" } } });
        let d = Draft { path: path.clone(), id: "notes".into() };
        d.write(&args);
        let v = crate::fsops::read_json(&path).unwrap();
        assert_eq!((v["title"].as_str(), v["size"].as_str(), v["spec"]["type"].as_str()), (Some("Notes"), Some("2x2"), Some("Text")));
        d.end(&Ok::<(), String>(()));
        assert!(!path.exists());
        let d = Draft { path: path.clone(), id: "notes".into() };
        d.write(&args);
        d.end(&Err::<(), String>("Invalid tile, fix it and try again:
spec.0: unknown type Foo".into()));
        let v = crate::fsops::read_json(&path).unwrap();
        assert_eq!(v["failed"].as_str(), Some("spec.0: unknown type Foo"));
        assert!(sketch(&json!({ "id": "x" }), "x").is_none(), "nothing to draw without a spec or recipe");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

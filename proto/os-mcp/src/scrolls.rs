//! Scrolls: documents the agent writes for the user to read at leisure (os-docs keeps them in
//! ~/artifacts/docs/<id>/, every version kept). `artifact_create` writes one and, unless `show` is
//! false, opens it as a scroll: a floating reader window (os-scroll) the user closes when done; the
//! document stays and the artifacts key on the orb lists it. `artifact_update` makes a new version
//! (an open scroll follows it live), `artifact_delete` moves it to the attic.
//!
//! The shell hears about changes through its inbox: `/artifacts-reload` (the list changed: the panel and
//! the key's unread dot follow) and `/scroll <id>` (open it now).
use crate::attic;
use crate::inbox;
use crate::registry::{object, ok, opt, Outcome, Tool};
use os_docs::{Meta, Store};
use serde_json::{json, Value};

/// The rules for when a scroll is the right answer, shared by the tool descriptions.
const WHEN: &str = "Use a scroll when a finished piece of reading is ready for the user: a research result (\"research X\"), \
a document or report, a summary (the daily summary or morning brief too), a list of findings about something, a plan, \
anything longer worth reading at leisure; then reply in chat with one short sentence. Short answers stay chat replies. \
Never during coding or project work: when you are working in a repo or project folder (writing code, editing project \
files), notes, plans, READMEs and findings go in that project as normal .md files, where the user's workflow expects them, \
not as artifacts, and no floating window interrupts the user. If unsure, a project task gets a normal file; a question or \
a task whose deliverable is something to read gets a scroll.";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "artifact_create",
        describe: || {
            format!(
                "Writes a Markdown document for the user and opens it as a scroll: a calm floating reader window they close \
                 when done (the document stays; the artifacts key on the orb lists every one). {WHEN} Markdown: headings, \
                 lists, checklists (- [ ] / - [x]), tables, quotes, fenced code. Returns the id for artifact_update. \
                 show=false only stores it (it shows as unread on the artifacts key)."
            )
        },
        schema: || {
            object(
                json!({
                    "title": { "type": "string", "description": "short title, e.g. \"Laptop battery findings\"" },
                    "markdown": { "type": "string", "description": "the whole document in Markdown" },
                    "summary": { "type": "string", "description": "optional: one line on what the user asked for" },
                    "show": { "type": "boolean", "description": "open it as a scroll now (default true)" }
                }),
                &["title", "markdown"],
            )
        },
        run: create,
    },
    Tool {
        name: "artifact_update",
        describe: || {
            "Makes a new version of a scroll (artifact): give the whole new `markdown`, or `patch`, exact find/replace edits \
             where each find occurs once. Earlier versions are kept. An open scroll refreshes at once and marks what changed. \
             Use it when the user asks to change a document, instead of making a new one."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string" },
                    "markdown": { "type": "string", "description": "the whole new document" },
                    "patch": {
                        "type": "array",
                        "description": "edits instead of markdown",
                        "items": { "type": "object", "properties": { "find": { "type": "string" }, "replace": { "type": "string" } }, "required": ["find", "replace"] }
                    }
                }),
                &["id"],
            )
        },
        run: update,
    },
    Tool {
        name: "artifact_list",
        describe: || "Lists the user's scrolls (artifacts): id, title, versions, last update, pinned first. query filters by words.".into(),
        schema: || object(json!({ "query": { "type": "string" } }), &[]),
        run: list,
    },
    Tool {
        name: "artifact_read",
        describe: || "Reads a scroll's Markdown (the newest version, or `version`).".into(),
        schema: || object(json!({ "id": { "type": "string" }, "version": { "type": "integer", "minimum": 1 } }), &["id"]),
        run: read,
    },
    Tool {
        name: "artifact_show",
        describe: || "Opens a scroll (artifact) for the user to read: a floating reader window.".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: show,
    },
    Tool {
        name: "artifact_delete",
        describe: || "Moves a scroll (artifact) with all its versions to the attic (restorable for 7 days with restore). Only when the user asks.".into(),
        schema: || object(json!({ "id": { "type": "string" }, "reason": { "type": "string" } }), &["id"]),
        run: delete,
    },
];

fn store() -> Store {
    #[cfg(test)]
    if let Some(root) = tests::ROOT.with(|r| r.borrow().clone()) {
        return Store::new(root);
    }
    Store::open_default()
}

/// Tells the shell (never from tests: the inbox is the real shell's).
fn tell_shell(line: &str) {
    if !cfg!(test) {
        let _ = inbox::send(line);
    }
}

/// A required, non-empty string argument (not trimmed: Markdown keeps its whitespace).
fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    match opt(args, key) {
        None => Err(format!("{key} is required")),
        Some(Value::String(s)) if s.trim().is_empty() => Err(format!("{key} is empty")),
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn optional_text<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match opt(args, key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn id_arg(args: &Value) -> Result<&str, String> {
    let id = text(args, "id")?.trim();
    if !os_docs::id_ok(id) {
        return Err(format!("\"{}\" is not an artifact id; artifact_list shows them", os_docs::one_line(id, 70)));
    }
    Ok(id)
}

fn when(ts: u64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

/// Rows the artifacts tile gets at most (its search filters these).
const TILE_ROWS: usize = 40;

/// The artifacts tile's data (`os-mcp artifacts-list`): the documents in the artifacts panel's order
/// (pinned first, then newest), each its title, when it last changed (unix seconds: the tile draws the
/// age, so the data only changes when a document does and the tile blooms then) and the step that opens
/// it as the panel does (`scroll`, os-genui ops.rs).
pub fn tile_data() -> Value {
    let list = store().list();
    let rows: Vec<Value> = list.iter().take(TILE_ROWS).map(|m| json!({ "id": m.id, "name": m.title, "ts": m.updated, "do": { "scroll": m.id } })).collect();
    json!({ "count": list.len(), "newest": list.first().map(|m| m.title.clone()).unwrap_or_default(), "rows": rows })
}

fn line(m: &Meta) -> String {
    format!("- {}: {} (v{}, updated {}{})", m.id, m.title, m.versions, when(m.updated), if m.pinned { ", pinned" } else { "" })
}

fn create(args: &Value) -> Outcome {
    let title = text(args, "title")?;
    let markdown = text(args, "markdown")?;
    let summary = optional_text(args, "summary")?.unwrap_or("");
    let show = match opt(args, "show") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("show must be true or false".into()),
    };
    let meta = store().create(title, markdown, summary, os_docs::now_secs())?;
    tell_shell("/artifacts-reload");
    if show {
        tell_shell(&format!("/scroll {}", meta.id));
    }
    ok(format!(
        "Created artifact {} \"{}\" (v1){}. Change it with artifact_update {{\"id\": \"{}\"}}. Tell the user in one short sentence; do not repeat the document in chat.",
        meta.id,
        meta.title,
        if show { ", shown as a scroll" } else { ", stored (unread on the artifacts key)" },
        meta.id
    ))
}

/// The patch argument as (find, replace) pairs.
fn edits(v: &Value) -> Result<Vec<(String, String)>, String> {
    let items = v.as_array().ok_or("patch must be an array of {find, replace}")?;
    items
        .iter()
        .enumerate()
        .map(|(i, e)| match (e.get("find").and_then(Value::as_str), e.get("replace").and_then(Value::as_str)) {
            (Some(f), Some(r)) => Ok((f.to_string(), r.to_string())),
            _ => Err(format!("patch[{i}] needs string find and replace")),
        })
        .collect()
}

fn update(args: &Value) -> Outcome {
    let id = id_arg(args)?;
    let s = store();
    let body = match (optional_text(args, "markdown")?, opt(args, "patch")) {
        (Some(_), Some(_)) => return Err("give markdown or patch, not both".into()),
        (None, None) => return Err("give markdown (the whole new document) or patch".into()),
        (Some(m), None) => m.to_string(),
        (None, Some(p)) => {
            let (_, _, current) = s.read(id, None)?;
            os_docs::apply_edits(&current, &edits(p)?)?
        }
    };
    let (meta, changed) = s.update(id, &body, os_docs::now_secs())?;
    if !changed {
        return ok(format!("Nothing changed: {id} already reads like that (v{}).", meta.versions));
    }
    tell_shell("/artifacts-reload");
    ok(format!("Updated {id} to v{}. An open scroll shows it now.", meta.versions))
}

fn list(args: &Value) -> Outcome {
    let query = optional_text(args, "query")?.unwrap_or("");
    let rows: Vec<String> = store().list().iter().filter(|m| os_docs::matches(m, query, str::to_lowercase)).map(line).collect();
    ok(if rows.is_empty() { "No artifacts.".into() } else { rows.join("\n") })
}

fn read(args: &Value) -> Outcome {
    let id = id_arg(args)?;
    let version = match opt(args, "version") {
        None => None,
        Some(v) => Some(v.as_u64().filter(|n| *n >= 1 && *n <= u32::MAX as u64).ok_or("version must be a whole number from 1")? as u32),
    };
    let (meta, v, text) = store().read(id, version)?;
    ok(format!("# {} ({} v{v} of {}, updated {})\n\n{text}", meta.title, meta.id, meta.versions, when(meta.updated)))
}

fn show(args: &Value) -> Outcome {
    let id = id_arg(args)?;
    let meta = store().meta(id)?;
    tell_shell(&format!("/scroll {id}"));
    ok(format!("Showing \"{}\" as a scroll.", meta.title))
}

fn delete(args: &Value) -> Outcome {
    let id = id_arg(args)?;
    let s = store();
    let meta = s.meta(id)?;
    let reason = optional_text(args, "reason")?.filter(|r| !r.trim().is_empty()).unwrap_or("artifact deleted");
    let entry = attic::store(&s.dir(id)?, &format!("scroll-{id}"), reason, false)?;
    tell_shell("/artifacts-reload");
    ok(format!("Moved \"{}\" to the attic as {entry} (restore brings it back within 7 days).", meta.title))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local! {
        pub(crate) static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    fn with_root(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-mcp-scrolls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        ROOT.with(|r| *r.borrow_mut() = Some(d.join("docs")));
        d
    }

    fn err(r: Outcome) -> String {
        r.err().expect("an error")
    }

    #[test]
    fn arguments_are_checked() {
        let d = with_root("args");
        assert!(err(create(&json!({ "markdown": "x" }))).contains("title is required"));
        assert!(err(create(&json!({ "title": "T", "markdown": "  " }))).contains("markdown is empty"));
        assert!(err(create(&json!({ "title": 3, "markdown": "x" }))).contains("title must be a string"));
        assert!(err(create(&json!({ "title": "T", "markdown": "x", "show": "yes" }))).contains("show must be"));
        assert!(err(create(&json!({ "title": "T", "markdown": "x", "summary": 1 }))).contains("summary must be"));
        assert!(err(update(&json!({ "id": "../etc", "markdown": "x" }))).contains("not an artifact id"));
        assert!(err(read(&json!({ "id": "a/b" }))).contains("not an artifact id"));
        assert!(err(show(&json!({}))).contains("id is required"));
        assert!(err(read(&json!({ "id": "nope" }))).contains("no document"));
        // A tile may not take the docs folder's name.
        assert!(crate::artifact::writable_id("docs").is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    /// The tile lists what the panel lists, in its order, and each row opens the panel's way.
    #[test]
    fn the_tile_lists_documents_as_the_panel_does() {
        let d = with_root("tile");
        assert_eq!(tile_data(), json!({ "count": 0, "newest": "", "rows": [] }));
        let s = store();
        s.create("Old notes", "a", "", 100).unwrap();
        s.create("Trip plan", "b", "", 300).unwrap();
        s.create("Battery findings", "c", "", 200).unwrap();
        s.set_pinned("old-notes", true).unwrap();
        let data = tile_data();
        let ids: Vec<&str> = data["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        let mut panel = s.list();
        os_docs::ordered(&mut panel);
        assert_eq!(ids, panel.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), "the panel's order");
        assert_eq!(ids, ["old-notes", "trip-plan", "battery-findings"], "pinned first, then newest");
        let row = &data["rows"][1];
        assert_eq!((row["name"].as_str(), row["ts"].as_u64()), (Some("Trip plan"), Some(300)));
        // Pressing a row is the panel's Enter: /scroll <id> (show_scroll in the shell).
        assert_eq!(row["do"], json!({ "scroll": "trip-plan" }));
        let ops = crate::spec::ops::parse_row(&row["do"]).unwrap();
        let fx = crate::spec::ops::apply(&mut json!({}), &ops, &Value::Null, crate::spec::ops::Clock { now: 0.0, today: 0.0 }).unwrap();
        assert_eq!(fx, vec![crate::spec::ops::Effect::Scroll("trip-plan".into())]);
        assert_eq!(data["count"], 3);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn create_update_read_delete() {
        let d = with_root("flow");
        let r = create(&json!({ "title": "Battery findings", "markdown": "# Battery\n\n- cycles: 312", "show": false })).unwrap();
        assert!(r.text.contains("battery-findings"), "{}", r.text);
        assert!(err(update(&json!({ "id": "battery-findings" }))).contains("give markdown"));
        assert!(err(update(&json!({ "id": "battery-findings", "markdown": "a", "patch": [] }))).contains("not both"));
        assert!(err(update(&json!({ "id": "battery-findings", "patch": [{ "find": "x" }] }))).contains("patch[0]"));
        assert!(err(update(&json!({ "id": "battery-findings", "patch": "x" }))).contains("array"));
        assert!(err(update(&json!({ "id": "battery-findings", "patch": [{ "find": "nothing", "replace": "y" }] }))).contains("not in the document"));
        let r = update(&json!({ "id": "battery-findings", "patch": [{ "find": "312", "replace": "318" }] })).unwrap();
        assert!(r.text.contains("v2"), "{}", r.text);
        assert!(update(&json!({ "id": "battery-findings", "markdown": "# Battery\n\n- cycles: 318" })).unwrap().text.contains("Nothing changed"));
        assert!(read(&json!({ "id": "battery-findings" })).unwrap().text.contains("cycles: 318"));
        assert!(read(&json!({ "id": "battery-findings", "version": 1 })).unwrap().text.contains("cycles: 312"));
        assert!(err(read(&json!({ "id": "battery-findings", "version": 0 }))).contains("version"));
        assert!(err(read(&json!({ "id": "battery-findings", "version": "2" }))).contains("version"));
        assert!(list(&json!({ "query": "battery" })).unwrap().text.contains("battery-findings: Battery findings (v2"));
        assert_eq!(list(&json!({ "query": "paris" })).unwrap().text, "No artifacts.");
        let _ = std::fs::remove_dir_all(d);
    }
}

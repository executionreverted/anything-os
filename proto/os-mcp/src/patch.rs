//! tile_patch: small edits to a tile without writing its spec again. The ops are a subset of RFC 6902
//! JSON Patch (add, replace, remove) on the tile's document: {title, size, spec, detail, actions, menu,
//! source, material, plate, tone, salience, motion, views, every, keys, logic} and, for a kit tile, {params} (changing a param
//! expands the kit again; the other ops then apply on top). What a patch does not touch carries over,
//! a recipe tile's smaller designs (variants) too while its spec, size and source stay as they were. A path is a JSON pointer ("/spec/children/0/props/text")
//! or the dotted form the checks print ("spec.children[0].props.text"). The result goes through the same
//! AutoFix and checks as render_ui and is one history entry: the reply names the version to revert to.
//! `from` copies another tile first, with or without ops (a new tile like a kept one: tile_recall offers
//! it); the copy goes to the workspace its id names, or `workspace`.
use crate::artifact;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::tiles;
use serde_json::{json, Map, Value};

const MAX_OPS: usize = 24;
/// The parts of a tile a patch may touch.
const ROOTS: &[&str] = &["title", "size", "spec", "detail", "actions", "menu", "source", "material", "plate", "tone", "salience", "motion", "params", "views", "every", "keys", "logic"];
/// What carries over from the view into render_ui arguments (tone and variants are set on the view
/// after the checks: render_ui does not take them).
const CARRY: &[&str] = &["title", "size", "spec", "detail", "actions", "menu", "source", "material", "plate", "tone", "salience", "motion", "data_file", "workspace", "variants", "views", "every", "keys", "logic"];
/// Ops on these make a recipe tile's variants stale.
const RESHAPE: &[&str] = &["spec", "size", "source", "params"];

pub const TOOLS: &[Tool] = &[Tool {
    name: "tile_patch",
    describe: || {
        "Edits a tile with JSON Patch ops instead of rendering it again. Paths: /title, /size, /source/every, \
         /spec/children/1/props/label (or LINT's spec.children[1].props.label), /plate, /actions/-, a kit's \
         /params/<name>. Checked like render_ui; one undo step. from:<id> makes a new tile from a copy (ops \
         optional; workspace:<name> places it on a workspace)."
            .into()
    },
    schema: || {
        object(
            json!({
                "id": { "type": "string" },
                "ops": { "type": "array", "items": { "type": "object", "properties": {
                    "op": { "type": "string", "enum": ["add", "replace", "remove"] },
                    "path": { "type": "string" },
                    "value": {}
                }, "required": ["op", "path"] } },
                "from": { "type": "string" },
                "workspace": { "type": "string" }
            }),
            &["id"],
        )
    },
    run,
}];

/// A dotted path ("spec.children[0].props.text") as a JSON pointer; a pointer stays as it is.
pub fn pointer(path: &str) -> String {
    let p = path.trim();
    if p.starts_with('/') || p.is_empty() {
        return p.to_string();
    }
    let mut out = String::new();
    for part in p.split('.') {
        let mut rest = part;
        let name = rest.split('[').next().unwrap_or("");
        if !name.is_empty() {
            out.push('/');
            out.push_str(&name.replace('~', "~0").replace('/', "~1"));
        }
        rest = &rest[name.len()..];
        while let Some(open) = rest.strip_prefix('[') {
            let (idx, after) = open.split_once(']').unwrap_or((open, ""));
            out.push('/');
            out.push_str(idx.trim().trim_matches('"'));
            rest = after;
        }
    }
    out
}

fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

/// Applies one op to `doc`. Errors name the op's path.
pub fn apply(doc: &mut Value, op: &str, path: &str, value: Option<&Value>) -> Result<(), String> {
    let ptr = pointer(path);
    let tokens: Vec<String> = ptr.split('/').skip(1).map(unescape).collect();
    let Some((last, parents)) = tokens.split_last() else { return Err(format!("{path}: the whole tile cannot be replaced; name a part")) };
    let parent = parents.iter().try_fold(&mut *doc, |node, t| match node {
        Value::Object(m) => m.get_mut(t),
        Value::Array(a) => t.parse::<usize>().ok().and_then(move |i| a.get_mut(i)),
        _ => None,
    });
    let Some(parent) = parent else { return Err(format!("{path}: no such place in the tile")) };
    let need = || value.cloned().ok_or_else(|| format!("{path}: {op} needs a value"));
    match (op, parent) {
        ("add", Value::Object(m)) => {
            m.insert(last.clone(), need()?);
        }
        ("replace", Value::Object(m)) => match m.get_mut(last.as_str()) {
            Some(slot) => *slot = need()?,
            // A prop that is not set yet: replace means set it.
            None => {
                m.insert(last.clone(), need()?);
            }
        },
        ("remove", Value::Object(m)) => {
            m.remove(last.as_str()).ok_or_else(|| format!("{path}: nothing to remove"))?;
        }
        ("add", Value::Array(a)) if last == "-" => a.push(need()?),
        (op, Value::Array(a)) => {
            let i: usize = last.parse().map_err(|_| format!("{path}: \"{last}\" is not an index"))?;
            match op {
                "add" if i <= a.len() => a.insert(i, need()?),
                "replace" if i < a.len() => a[i] = need()?,
                "remove" if i < a.len() => {
                    a.remove(i);
                }
                _ => return Err(format!("{path}: index {i} is out of range (the list has {})", a.len())),
            }
        }
        (_, other) => return Err(format!("{path}: {} is not an object or list", other.to_string().chars().take(40).collect::<String>())),
    }
    Ok(())
}

/// The op's verb: add, replace or remove ("set" reads as replace, "delete" as remove).
fn verb(op: &Value) -> Result<&'static str, String> {
    match op["op"].as_str().unwrap_or("").to_lowercase().as_str() {
        "add" | "insert" | "append" => Ok("add"),
        "replace" | "set" | "update" => Ok("replace"),
        "remove" | "delete" => Ok("remove"),
        other => Err(format!("op \"{other}\": add, replace or remove")),
    }
}

/// What a patch produces.
pub struct Patched {
    /// The render_ui arguments.
    pub doc: Value,
    /// The kit tag, for a kit tile.
    pub kit: Option<Value>,
    /// A short summary of the ops.
    pub summary: String,
    /// The collection the kit makes or widens ({name, fields}), written once the tile is valid.
    pub collection: Option<Value>,
}

/// Whether `from` makes a new tile (a copy) rather than patching `id` itself.
fn copies(id: &str, from: &str) -> bool {
    !from.is_empty() && from != id
}

/// The render_ui arguments a patch produces. A copy (`from`) may come without ops; it goes to
/// `workspace`, else the workspace its id names, else the desktop the user is on.
pub fn patched(id: &str, from: &str, ops: &[Value], workspace: &str) -> Result<Patched, String> {
    let source_id = if from.is_empty() { id } else { from };
    crate::artifact::writable_id(source_id).map_err(|_| format!("There is no tile named \"{source_id}\"."))?;
    let view = artifact::read_view(source_id).ok_or_else(|| format!("There is no tile named \"{source_id}\"."))?;
    if view["kind"].as_str() == Some("deck") {
        return Err(format!("\"{source_id}\" is a deck; use update_slide"));
    }
    let least = if copies(id, from) { 0 } else { 1 };
    if ops.len() < least || ops.len() > MAX_OPS {
        return Err(format!("ops: {least} to {MAX_OPS} operations"));
    }
    let mut doc = Map::new();
    for k in CARRY {
        if let Some(v) = view.get(*k).filter(|v| !v.is_null()) {
            doc.insert((*k).to_string(), v.clone());
        }
    }
    let mut kit = view.get("kit").filter(|k| k.is_object()).cloned();
    if let Some(k) = &kit {
        doc.insert("params".into(), k["params"].clone());
    }
    let mut doc = Value::Object(doc);
    let mut said = Vec::new();
    let mut collection = None;
    let (param_ops, other_ops): (Vec<&Value>, Vec<&Value>) = ops.iter().partition(|o| pointer(o["path"].as_str().unwrap_or("")).starts_with("/params"));
    for o in param_ops.iter().chain(other_ops.iter()) {
        let path = o["path"].as_str().unwrap_or("");
        let root = pointer(path).split('/').nth(1).unwrap_or("").to_string();
        if !ROOTS.contains(&root.as_str()) {
            return Err(format!("{path}: patch one of /{}", ROOTS.join(", /")));
        }
        if root == "params" && kit.is_none() {
            return Err(format!("{path}: \"{source_id}\" was not made by a kit; patch /spec instead"));
        }
        let v = verb(o)?;
        apply(&mut doc, v, path, o.get("value"))?;
        said.push(format!("{v} {}", pointer(path)));
        // After the last param op, the kit is expanded again with the new params.
        if root == "params" && param_ops.last().is_some_and(|l| std::ptr::eq(*l, *o)) {
            let k = kit.as_mut().expect("a kit tile");
            let found = crate::kits::find(k["id"].as_str().unwrap_or(""))?;
            // The kit draws at its own size (the desktop may have shrunk the tile to fit), unless the patch sets one.
            let sized = ops.iter().any(|o| pointer(o["path"].as_str().unwrap_or("")) == "/size");
            let size = if sized { doc["size"].as_str().unwrap_or("").to_string() } else { String::new() };
            let e = crate::kits::expand(found, Some(&doc["params"]), &size)?;
            k["params"] = Value::Object(e.params.clone());
            let keep_title = doc["title"].clone();
            for key in ["spec", "detail", "recipe", "fields", "source", "size", "variants"] {
                if let Some(o) = doc.as_object_mut().filter(|_| key != "size" || !sized) {
                    o.remove(key);
                }
            }
            collection = e.args.get("_collection").cloned();
            for (key, val) in e.args.as_object().into_iter().flatten() {
                if key != "state" && key != "title" && key != "_collection" {
                    doc[key] = val.clone();
                }
            }
            doc["title"] = keep_title;
        }
    }
    let reshaped = ops.iter().any(|o| RESHAPE.contains(&pointer(o["path"].as_str().unwrap_or("")).split('/').nth(1).unwrap_or("")));
    if let Some(o) = doc.as_object_mut() {
        o.remove("params");
        // A recipe a kit chose stays a recipe: render_ui expands it with the source's data and designs
        // its smaller sizes again.
        if reshaped {
            o.remove("variants");
        }
    }
    doc["id"] = json!(id);
    if copies(id, from) {
        let to = Some(workspace).filter(|w| !w.is_empty()).map(str::to_string).or_else(|| crate::workspaces::scope(id, &Value::Null));
        match to {
            Some(w) => doc["workspace"] = json!(w),
            None => {
                if let Some(o) = doc.as_object_mut() {
                    o.remove("workspace");
                }
            }
        }
    }
    let mut summary = said.join(", ");
    if summary.chars().count() > 160 {
        summary = format!("{}…", summary.chars().take(159).collect::<String>());
    }
    Ok(Patched { doc, kit, summary, collection })
}

/// A patch made ready to write: checked like render_ui, what it was made from kept (the tile editor,
/// tileform.rs, previews and saves through this too). Returns the summary of the ops with it.
pub(crate) fn prepare_patched(id: &str, from: &str, ops: &[Value], workspace: &str) -> Result<(tiles::Prepared, String), String> {
    let Patched { mut doc, kit, summary, collection } = patched(id, from, ops, workspace)?;
    // render_ui does not take these; they go on the view once it is checked.
    let (tone, variants) = match doc.as_object_mut() {
        Some(o) => (o.remove("tone"), o.remove("variants")),
        None => (None, None),
    };
    match tone.as_ref().map(|t| t.as_str()) {
        None | Some(Some("default" | "inverse")) => {}
        _ => return Err("/tone: default or inverse".into()),
    }
    let old = artifact::read_view(if from.is_empty() { id } else { from });
    let mut p = crate::collections::with_planned(collection.as_ref(), || tiles::prepare(&doc))?;
    p.collection = collection;
    let recipe = old.as_ref().map(|o| o["recipe"].clone()).unwrap_or(Value::Null);
    let keep: Vec<(&str, Value)> =
        vec![("kit", kit.unwrap_or(Value::Null)), ("recipe", recipe), ("tone", tone.unwrap_or(Value::Null)), ("variants", variants.unwrap_or(Value::Null))];
    p.mark_patch(&keep);
    Ok((p, summary))
}

fn run(args: &Value) -> Outcome {
    let id = tiles::normalize_id(arg(args, "id")).0;
    let from = arg(args, "from");
    let ops = match opt(args, "ops") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or("ops: an array of {op, path, value}")?,
    };
    if from.is_empty() && artifact::read_view(&id).is_none() {
        return Err(format!("There is no tile named \"{id}\". Give from:<id> to start a new tile from another one."));
    }
    let (p, summary) = prepare_patched(&id, from, &ops, arg(args, "workspace"))?;
    let head = if !copies(&id, from) {
        format!("Patched \"{id}\": {summary}. Undo: revert {{\"id\":\"{id}\",\"version\":{{version}}}}.")
    } else if summary.is_empty() {
        format!("Tile \"{id}\" placed as a copy of \"{from}\".")
    } else {
        format!("Tile \"{id}\" placed as a copy of \"{from}\": {summary}.")
    };
    let text = tiles::place_noted(p, &format!("tile_patch: {summary}"), Some(&head))?;
    crate::turnlog::rendered();
    ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotted_paths_become_pointers() {
        assert_eq!(pointer("spec.children[0].props.text"), "/spec/children/0/props/text");
        assert_eq!(pointer("/source/every"), "/source/every");
        assert_eq!(pointer("actions[2]"), "/actions/2");
    }

    #[test]
    fn ops_add_replace_and_remove() {
        let mut doc = json!({ "title": "A", "spec": { "type": "Stack", "children": [{ "type": "Text", "props": { "text": "x" } }] }, "actions": [] });
        apply(&mut doc, "replace", "/title", Some(&json!("B"))).unwrap();
        apply(&mut doc, "replace", "spec.children[0].props.text", Some(&json!("y"))).unwrap();
        apply(&mut doc, "add", "/spec/children/-", Some(&json!({ "type": "Divider" }))).unwrap();
        apply(&mut doc, "add", "/spec/children/0", Some(&json!({ "type": "Heading", "props": { "text": "H" } }))).unwrap();
        apply(&mut doc, "add", "/actions/-", Some(&json!({ "label": "Go", "refresh": true }))).unwrap();
        apply(&mut doc, "replace", "/spec/children/1/props/tone", Some(&json!("muted"))).unwrap();
        apply(&mut doc, "remove", "/spec/children/2", None).unwrap();
        assert_eq!(doc["title"], "B");
        assert_eq!(doc["spec"]["children"].as_array().unwrap().len(), 2);
        assert_eq!(doc["spec"]["children"][0]["type"], "Heading");
        assert_eq!(doc["spec"]["children"][1]["props"], json!({ "text": "y", "tone": "muted" }));
        assert_eq!(doc["actions"][0]["label"], "Go");
        assert!(apply(&mut doc, "remove", "/spec/children/9", None).unwrap_err().contains("out of range"));
        assert!(apply(&mut doc, "replace", "/nope/x", Some(&json!(1))).unwrap_err().contains("no such place"));
        assert!(apply(&mut doc, "add", "/title", None).unwrap_err().contains("needs a value"));
        assert!(verb(&json!({ "op": "move" })).is_err());
        assert_eq!(verb(&json!({ "op": "set" })).unwrap(), "replace");
    }
}

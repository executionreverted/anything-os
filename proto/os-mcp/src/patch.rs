//! tile_patch: small edits to a tile without writing its spec again. The ops are a subset of RFC 6902
//! JSON Patch (add, replace, remove) on the tile's document: {title, size, spec, detail, actions, menu,
//! source, material, salience, motion} and, for a kit tile, {params} (changing a param expands the
//! kit again; the other ops then apply on top). A path is a JSON pointer ("/spec/children/0/props/text")
//! or the dotted form the checks print ("spec.children[0].props.text"). The result goes through the same
//! AutoFix and checks as render_ui and is one history entry: the reply names the version to revert to.
//! `from` copies another tile first (a new tile like a kept one: tile_recall offers it).
use crate::artifact;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::tiles;
use serde_json::{json, Map, Value};

const MAX_OPS: usize = 24;
/// The parts of a tile a patch may touch.
const ROOTS: &[&str] = &["title", "size", "spec", "detail", "actions", "menu", "source", "material", "salience", "motion", "params"];
/// What carries over from the view into render_ui arguments.
const CARRY: &[&str] = &["title", "size", "spec", "detail", "actions", "menu", "source", "material", "salience", "motion", "data_file", "workspace"];

pub const TOOLS: &[Tool] = &[Tool {
    name: "tile_patch",
    describe: || {
        "Edits a tile with JSON Patch ops instead of rendering it again. Paths: /title, /size, /source/every, \
         /spec/children/1/props/label (or LINT's spec.children[1].props.label), /actions/-, a kit's \
         /params/<name>. Checked like render_ui; one undo step. from:<id> makes a new tile from a copy."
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
                "from": { "type": "string" }
            }),
            &["id", "ops"],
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

/// The render_ui arguments a patch produces, with the kit tag (if any) and a short summary of the ops.
pub fn patched(id: &str, from: &str, ops: &[Value]) -> Result<(Value, Option<Value>, String), String> {
    let source_id = if from.is_empty() { id } else { from };
    let view = artifact::read_view(source_id).ok_or_else(|| format!("There is no tile named \"{source_id}\"."))?;
    if view["kind"].as_str() == Some("deck") {
        return Err(format!("\"{source_id}\" is a deck; use update_slide"));
    }
    if ops.is_empty() || ops.len() > MAX_OPS {
        return Err(format!("ops: 1 to {MAX_OPS} operations"));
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
            for key in ["spec", "detail", "recipe", "fields", "source", "size"] {
                if let Some(o) = doc.as_object_mut().filter(|_| key != "size" || !sized) {
                    o.remove(key);
                }
            }
            if let Some(c) = e.args.get("_collection") {
                crate::collections::ensure(c["name"].as_str().unwrap_or(""), &c["fields"])?;
            }
            for (key, val) in e.args.as_object().into_iter().flatten() {
                if key != "state" && key != "title" && key != "_collection" {
                    doc[key] = val.clone();
                }
            }
            doc["title"] = keep_title;
        }
    }
    if let Some(o) = doc.as_object_mut() {
        o.remove("params");
    }
    // A recipe a kit chose is expanded here, so later patches see its spec.
    if doc.get("recipe").is_some() {
        let r = crate::recipes::find(doc["recipe"].as_str().unwrap_or(""))?;
        let has_source = doc.get("source").is_some() || r.default_source(&doc).is_some();
        let x = crate::recipes::expand(r, &doc, has_source, None)?;
        doc["spec"] = x.spec;
        doc["size"] = json!(x.size);
        if doc.get("source").is_none() {
            if let Some(s) = r.default_source(&doc) {
                doc["source"] = s;
            }
        }
        if let Some(o) = doc.as_object_mut() {
            o.remove("recipe");
            o.remove("fields");
        }
    }
    doc["id"] = json!(id);
    if !from.is_empty() && from != id {
        // A copy is a new tile on the desktop the user is on, unless the patch says otherwise.
        if let Some(o) = doc.as_object_mut() {
            o.remove("workspace");
        }
    }
    let mut summary = said.join(", ");
    if summary.chars().count() > 160 {
        summary = format!("{}…", summary.chars().take(159).collect::<String>());
    }
    Ok((doc, kit, summary))
}

fn run(args: &Value) -> Outcome {
    let id = tiles::normalize_id(arg(args, "id")).0;
    let from = arg(args, "from");
    let ops = opt(args, "ops").and_then(Value::as_array).cloned().ok_or("ops: an array of {op, path, value}")?;
    if from.is_empty() && artifact::read_view(&id).is_none() {
        return Err(format!("There is no tile named \"{id}\". Give from:<id> to start a new tile from another one."));
    }
    let (doc, kit, summary) = patched(&id, from, &ops)?;
    let old = artifact::read_view(if from.is_empty() { &id } else { from });
    let mut p = tiles::prepare(&doc)?;
    let recipe = old.as_ref().map(|o| o["recipe"].clone()).unwrap_or(Value::Null);
    let keep: Vec<(&str, Value)> = vec![("kit", kit.unwrap_or(Value::Null)), ("recipe", recipe)];
    p.mark_patch(&keep);
    let head = if from.is_empty() || from == id {
        format!("Patched \"{id}\": {summary}. Undo: revert {{\"id\":\"{id}\",\"version\":{{version}}}}.")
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

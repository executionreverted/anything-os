//! The manual edit side of every tile: the shell's edit sheet (os-shell tileedit.rs) reads a tile's form
//! here and saves through here, so the user never needs the agent to change a tile's content.
//!
//! `os-mcp tile-form <id>` prints the form: the tile's fields in fixed sections, each with a control
//! kind, its value and how it is checked. It is generated from what the tile already declares:
//! - a kit tile's typed params (kits.rs `P`): Text is a line, Num a stepper, List rows of words, Links
//!   rows of label and https:// address, Choice a segmented key row. A param named `url`, `every` or
//!   `collection` is the tile's source and sits in the Source section;
//! - the state the tile's own actions keep (tileact.rs `acts`): a list the user adds to and removes
//!   from is a row list of records (with its tick when it has one), a count is a stepper;
//! - an agent tile without a kit: its source (a command is shown, changing it is guarded: the shell
//!   asks before a changed command runs, the same ALLOW every agent command gets) and its spec as JSON
//!   (Advanced), checked by render_ui's checks.
//!
//! `os-mcp tile-edit '<json>'` applies one edit: {id, title?, plate?, params?, state?, spec?, source?,
//! preview?}. With `preview` nothing is written: it prints {view, state}, the tile as it would be, which
//! the shell draws in place while the sheet is open. Without it the edit is one history version (the
//! view and the state it replaces), then state.json and view.json in that order, the path tile_act and
//! render_ui take, so revert, the ledger and the agent see the same thing. A kit param goes through
//! tile_patch's path: the kit is expanded again by its own build function and checked like any tile.
//! Errors print {error, field} so the sheet shows them at the field.
use crate::artifact::{self, slug_ok};
use crate::fsops::write_json;
use crate::kits::{self, P};
use crate::paths::now_secs;
use crate::tileact::clean_text;
use serde_json::{json, Map, Value};

/// Params that say where a kit's data comes from: the Source section.
const SOURCE_PARAMS: &[&str] = &["url", "every", "collection"];
/// The kits whose tile is its own editor (the note kits): the sheet's Content offers to write in the tile.
pub const WRITES_ITSELF: &[&str] = &["notes", "sticky"];
/// The most records a state list keeps (tileact.rs).
const RECORDS_MAX: usize = 500;
/// The longest title.
const TITLE_MAX: usize = 40;

/// How a text or list value is checked (the shell checks as the user types, os-mcp again on save).
fn check_of(kit: &str, name: &str) -> &'static str {
    match (kit, name) {
        (_, "url") => "url",
        (_, "repo") => "repo",
        (_, "zones") => "zone",
        (_, "to") => "datetime",
        // The sheet offers the picture files (and the photo frame its folders) to pick from.
        ("picture", "file") => "image",
        ("photos", "dir") => "folder",
        _ => "",
    }
}

/// What a kit draws when a list param is left empty, shown as the rows to edit (an empty sheet over a
/// full tile would lie). None: the param starts empty.
fn default_of(kit: &str, name: &str) -> Option<Value> {
    match (kit, name) {
        ("sites", "links") => Some(Value::Array(
            kits::gallery::SITES.iter().map(|(label, url, icon)| json!({ "label": label, "url": url, "icon": icon })).collect(),
        )),
        ("tick", "items") => Some(json!(kits::gallery::TICK_ITEMS)),
        ("expenses", "categories") => Some(json!(kits::EXPENSE_CATEGORIES)),
        ("zones", "zones") => Some(json!(["Europe/London", "Asia/Tokyo"])),
        _ => None,
    }
}

/// A param's field.
fn param_field(kit: &str, p: &kits::Param, value: Option<&Value>) -> Value {
    let (kind, options) = match p.kind {
        P::Text => ("text", Value::Null),
        P::Num => ("num", Value::Null),
        P::List => ("list", Value::Null),
        P::Links => ("links", Value::Null),
        P::Choice(c) => ("choice", json!(c)),
    };
    let value = match value.filter(|v| !v.is_null() && v.as_array().map_or(true, |a| !a.is_empty())) {
        Some(v) => v.clone(),
        None => default_of(kit, p.name).unwrap_or(match p.kind {
            P::List | P::Links => json!([]),
            P::Num => Value::Null,
            _ => json!(""),
        }),
    };
    let value = match p.kind {
        // Links come as rows of {label, url}: a bare address is a row whose label is its host.
        P::Links => Value::Array(value.as_array().into_iter().flatten().map(link_row).collect()),
        _ => value,
    };
    let section = if SOURCE_PARAMS.contains(&p.name) { "source" } else { "content" };
    json!({ "key": format!("params.{}", p.name), "name": p.name, "section": section, "kind": kind, "options": options,
        "check": check_of(kit, p.name), "required": p.required, "value": value })
}

fn link_row(v: &Value) -> Value {
    match v {
        Value::String(u) => {
            let host = u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
            json!({ "label": host.split(['/', '.']).next().unwrap_or(""), "url": u })
        }
        other => other.clone(),
    }
}

/// The state lists the tile's actions manage: (list, field, check) for each list with an add and a
/// remove (a log the tile only appends to is not the user's list to edit).
fn record_lists(view: &Value) -> Vec<(String, String, Option<String>)> {
    let acts = view["acts"].as_object();
    let mut out: Vec<(String, String, Option<String>)> = Vec::new();
    for a in acts.into_iter().flat_map(|m| m.values()) {
        let (Some(list), Some("add")) = (a["list"].as_str(), a["op"].as_str()) else { continue };
        let removes = acts.into_iter().flat_map(|m| m.values()).any(|b| b["list"] == a["list"] && b["op"] == "remove");
        if !removes || out.iter().any(|(l, ..)| l == list) {
            continue;
        }
        let check = acts.into_iter().flat_map(|m| m.values()).find(|b| b["list"] == a["list"] && b["op"] == "toggle").and_then(|b| b["check"].as_str()).map(str::to_string);
        out.push((list.to_string(), a["field"].as_str().unwrap_or("text").to_string(), check));
    }
    out
}

/// A count the tile's actions keep (`count_acts`: inc, dec and reset on state.n).
fn counts(view: &Value) -> bool {
    let acts = &view["acts"];
    ["inc", "dec", "reset"].iter().all(|k| acts.get(*k).is_some()) && acts["reset"]["do"]["set"].get("n").is_some()
}

/// The form of a tile (`view` and its `state`).
pub fn form_of(id: &str, view: &Value, state: &Value) -> Value {
    let kit_id = view["kit"]["id"].as_str().unwrap_or("");
    let kit = kits::find(kit_id).ok().filter(|k| k.id == kit_id);
    let mut fields = Vec::new();
    if let Some(k) = kit {
        let params = &view["kit"]["params"];
        for p in k.params() {
            fields.push(param_field(k.id, p, params.get(p.name)));
        }
    }
    for (list, field, check) in record_lists(view) {
        let rows: Vec<Value> = state[list.as_str()].as_array().cloned().unwrap_or_default();
        fields.push(json!({ "key": format!("state.{list}"), "name": list, "section": "content", "kind": "records",
            "field": field, "tick": check, "check": "", "required": false, "value": rows }));
    }
    if counts(view) {
        fields.push(json!({ "key": "state.n", "name": "count", "section": "content", "kind": "num", "check": "", "required": false,
            "value": state["n"].as_f64().map_or(json!(0), |n| json!(n)) }));
    }
    let source = view.get("source").filter(|s| s.is_object()).map(|s| {
        let (kind, text) = if let Some(c) = s["command"].as_str() {
            ("command", c.to_string())
        } else if let Some(w) = s["watch"].as_array() {
            ("command", w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
        } else if let Some(u) = s["url"].as_str() {
            ("url", u.to_string())
        } else if let Some(c) = s["collection"].as_str() {
            ("collection", c.to_string())
        } else {
            ("other", String::new())
        };
        // A kit's source is its own template, changed through its params; an agent's may be changed here.
        json!({ "kind": kind, "text": text, "every": s["every"], "own": kit.is_some() })
    });
    let spec = if kit.is_none() { serde_json::to_string_pretty(&view["spec"]).ok().map(Value::String) } else { None };
    json!({
        "id": id,
        "title": view["title"].as_str().unwrap_or(id),
        "plate": view["plate"],
        "kit": kit.map(|k| k.id),
        "sizes": kit.map(|k| k.sizes()).unwrap_or(&[]),
        "writes_itself": WRITES_ITSELF.contains(&kit_id),
        "fields": fields,
        "source": source.unwrap_or(Value::Null),
        "spec": spec.unwrap_or(Value::Null),
    })
}

/// `os-mcp tile-form <id>`.
pub fn form(id: &str) -> Result<Value, String> {
    if !slug_ok(id) {
        return Err(format!("\"{id}\" is not a tile id"));
    }
    let view = artifact::read_view(id).ok_or_else(|| format!("There is no tile named \"{id}\"."))?;
    if view["kind"].as_str() == Some("deck") {
        return Err(format!("\"{id}\" is a deck"));
    }
    Ok(form_of(id, &view, &artifact::read_state(id).unwrap_or_else(|| json!({}))))
}

/// An edit's failure: the message and the field it belongs to ("" for the whole tile).
#[derive(Debug, PartialEq)]
pub struct Failed {
    pub error: String,
    pub field: String,
}

impl Failed {
    fn at(field: &str, error: impl Into<String>) -> Failed {
        Failed { error: error.into(), field: field.to_string() }
    }

    pub fn to_json(&self) -> Value {
        json!({ "error": self.error, "field": self.field })
    }
}

/// A web address the user may give a tile: https://, a host with a dot, no spaces.
pub fn url_ok(u: &str) -> bool {
    let Some(rest) = u.trim().strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !rest.chars().any(char::is_whitespace)
}

/// The field a kit's error names, if it names one of the tile's params.
fn field_of(err: &str, fields: &[Value]) -> String {
    fields
        .iter()
        .filter_map(|f| f["name"].as_str().map(|n| (n, f["key"].as_str().unwrap_or(""))))
        .find(|(n, _)| err.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == *n))
        .map(|(_, k)| k.to_string())
        .unwrap_or_default()
}

/// Checks the params the sheet sends before the kit sees them: the same rules the sheet shows inline.
fn check_params(form: &Value, params: &Map<String, Value>) -> Result<(), Failed> {
    for f in form["fields"].as_array().into_iter().flatten() {
        let (Some(name), key) = (f["name"].as_str(), f["key"].as_str().unwrap_or("")) else { continue };
        let Some(v) = params.get(name) else { continue };
        match (f["kind"].as_str().unwrap_or(""), f["check"].as_str().unwrap_or("")) {
            ("links", _) => {
                for (i, row) in v.as_array().into_iter().flatten().enumerate() {
                    if row["label"].as_str().map_or(true, |l| l.trim().is_empty()) {
                        return Err(Failed::at(&format!("{key}.{i}.label"), "A label, please"));
                    }
                    if !row["url"].as_str().is_some_and(url_ok) {
                        return Err(Failed::at(&format!("{key}.{i}.url"), "An https:// address"));
                    }
                }
            }
            ("text", "url") if v.as_str().is_some_and(|s| !s.is_empty() && !url_ok(s)) => return Err(Failed::at(key, "An https:// address")),
            ("text", "repo") if v.as_str().is_some_and(|s| !s.is_empty() && !crate::spec::action::gh_repo(s)) => {
                return Err(Failed::at(key, "A repo as owner/name"))
            }
            ("text", "image") if v.as_str().is_some_and(|s| !s.is_empty() && !kits::gallery::picture_ok(s)) => {
                return Err(Failed::at(key, "A picture file under ~/Pictures or ~/Documents"))
            }
            _ => {}
        }
    }
    Ok(())
}

/// The ops tile_patch takes for an edit's title, plate, params, spec and source.
fn patch_ops(edit: &Value) -> Result<Vec<Value>, Failed> {
    let mut ops = Vec::new();
    if let Some(t) = edit.get("title") {
        let t = clean_text(t.as_str().unwrap_or(""));
        if t.is_empty() {
            return Err(Failed::at("title", "A title, please"));
        }
        ops.push(json!({ "op": "replace", "path": "/title", "value": t.chars().take(TITLE_MAX).collect::<String>() }));
    }
    match edit.get("plate") {
        None => {}
        Some(Value::Null) => ops.push(json!({ "op": "remove", "path": "/plate" })),
        Some(p) => {
            let key = p.as_str().unwrap_or("");
            if crate::plates::PLATES.iter().all(|x| *x != key) {
                return Err(Failed::at("plate", format!("No hue \"{key}\"")));
            }
            ops.push(json!({ "op": "replace", "path": "/plate", "value": key }));
        }
    }
    for (name, v) in edit["params"].as_object().into_iter().flatten() {
        let empty = v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()) || v.as_array().is_some_and(Vec::is_empty);
        ops.push(if empty { json!({ "op": "remove", "path": format!("/params/{name}") }) } else { json!({ "op": "add", "path": format!("/params/{name}"), "value": v }) });
    }
    if let Some(spec) = edit.get("spec") {
        // The Advanced editor sends the JSON as typed.
        let spec = match spec {
            Value::String(s) => serde_json::from_str::<Value>(s).map_err(|e| Failed::at("spec", format!("Not JSON: {e}")))?,
            other => other.clone(),
        };
        ops.push(json!({ "op": "replace", "path": "/spec", "value": spec }));
    }
    if let Some(src) = edit.get("source") {
        ops.push(json!({ "op": "replace", "path": "/source", "value": src }));
    }
    Ok(ops)
}

/// The state after an edit's `state` part: each key one the form offers, records cleaned as tile_act
/// cleans the user's words, a count a number.
fn state_next(form: &Value, state: &Value, given: &Value) -> Result<Value, Failed> {
    let mut next = if state.is_object() { state.clone() } else { json!({}) };
    for (name, v) in given.as_object().into_iter().flatten() {
        let key = format!("state.{name}");
        let Some(f) = form["fields"].as_array().into_iter().flatten().find(|f| f["key"] == json!(key)) else {
            return Err(Failed::at(&key, format!("\"{name}\" is not something this tile lets you edit")));
        };
        match f["kind"].as_str() {
            Some("records") => {
                let (field, tick) = (f["field"].as_str().unwrap_or("text"), f["tick"].as_str());
                let mut rows = Vec::new();
                for (i, r) in v.as_array().into_iter().flatten().take(RECORDS_MAX).enumerate() {
                    let text = clean_text(r[field].as_str().unwrap_or(""));
                    if text.is_empty() {
                        return Err(Failed::at(&format!("{key}.{i}"), "Some text, please"));
                    }
                    let mut row = r.as_object().cloned().unwrap_or_default();
                    row.insert(field.to_string(), json!(text));
                    if let Some(t) = tick {
                        row.insert(t.to_string(), json!(r[t].as_bool().unwrap_or(false)));
                    }
                    row.entry("ts").or_insert(json!(now_secs()));
                    rows.push(Value::Object(row));
                }
                next[name.as_str()] = Value::Array(rows);
            }
            _ => match v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
                Some(n) if n.is_finite() && n.abs() <= 1e9 => next[name.as_str()] = if n.fract() == 0.0 { json!(n as i64) } else { json!(n) },
                _ => return Err(Failed::at(&key, "A number")),
            },
        }
    }
    Ok(next)
}

/// Applies (or, with `preview`, only computes) one edit of the sheet. Returns {view, state} for a
/// preview, {saved: version} once written.
pub fn edit(edit: &Value) -> Result<Value, Failed> {
    let id = edit["id"].as_str().unwrap_or("");
    let view = artifact::read_view(id).filter(|_| slug_ok(id)).ok_or_else(|| Failed::at("", format!("There is no tile named \"{id}\".")))?;
    let state = artifact::read_state(id).unwrap_or_else(|| json!({}));
    let form = form_of(id, &view, &state);
    if let Some(p) = edit["params"].as_object() {
        check_params(&form, p)?;
    }
    let ops = patch_ops(edit)?;
    let next_state = state_next(&form, &state, &edit["state"])?;
    let (mut next_view, collection) = if ops.is_empty() {
        (view.clone(), None)
    } else {
        let p = crate::patch::prepare_patched(id, "", &ops, "").map_err(|e| {
            let field = field_of(&e, form["fields"].as_array().map_or(&[][..], Vec::as_slice));
            Failed::at(if field.is_empty() && edit.get("spec").is_some() { "spec" } else { &field }, e)
        })?;
        (p.0.view().clone(), p.0.collection.clone())
    };
    let mut state_out = next_state;
    if edit["preview"].as_bool() == Some(true) {
        return Ok(json!({ "view": next_view, "state": state_out }));
    }
    if next_view == view && state_out == state {
        return Ok(json!({ "saved": Value::Null }));
    }
    if let Some(c) = collection {
        crate::collections::ensure(c["name"].as_str().unwrap_or(""), &c["fields"]).map_err(|e| Failed::at("", e))?;
    }
    let note = edit_note(edit);
    crate::history::push_with_state(id, &note).map_err(|e| Failed::at("", e))?;
    let saved = crate::history::latest(id);
    if let Some(o) = state_out.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    write_json(&artifact::state_path(id), &state_out).map_err(|e| Failed::at("", e))?;
    next_view["updated"] = json!(now_secs());
    artifact::write_view(id, &next_view).map_err(|e| Failed::at("", e))?;
    crate::intents::remember(id, &next_view);
    Ok(json!({ "saved": saved }))
}

/// The history note of an edit: what the user changed, by name.
fn edit_note(edit: &Value) -> String {
    let mut parts: Vec<String> = ["title", "plate", "spec", "source"].iter().filter(|k| edit.get(**k).is_some()).map(|k| k.to_string()).collect();
    parts.extend(edit["params"].as_object().into_iter().flatten().map(|(k, _)| k.clone()));
    parts.extend(edit["state"].as_object().into_iter().flatten().map(|(k, _)| k.clone()));
    format!("edited by the user: {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Every kit's form: every param maps to a control, every kit can be edited (its params, its
    /// state or at least its look), and a kit param's control matches its type.
    #[test]
    fn every_kit_has_a_form() {
        for k in kits::all() {
            let e = kits::expand_in(k, Some(&kits::tests::sample(k.id)), "", false).unwrap_or_else(|e| panic!("{}: {e}", k.id));
            let mut view = e.args.clone();
            view["kit"] = json!({ "id": k.id, "params": e.params });
            let f = form_of(k.id, &view, &e.args.get("state").cloned().unwrap_or(json!({})));
            let fields = f["fields"].as_array().unwrap();
            for p in k.params() {
                let field = fields.iter().find(|x| x["name"] == p.name).unwrap_or_else(|| panic!("{}: no field for {}", k.id, p.name));
                let kind = field["kind"].as_str().unwrap();
                let want = match p.kind {
                    P::Text => "text",
                    P::Num => "num",
                    P::List => "list",
                    P::Links => "links",
                    P::Choice(_) => "choice",
                };
                assert_eq!(kind, want, "{} {}", k.id, p.name);
                if let P::Choice(c) = p.kind {
                    assert_eq!(field["options"], json!(c), "{} {}", k.id, p.name);
                }
                assert!(["content", "source"].contains(&field["section"].as_str().unwrap()));
            }
            for f in fields {
                assert!(["text", "num", "list", "links", "choice", "records"].contains(&f["kind"].as_str().unwrap()), "{}: {f}", k.id);
            }
            assert_eq!(f["kit"], json!(k.id));
            assert!(!f["title"].as_str().unwrap().is_empty(), "{}: a title to edit", k.id);
        }
    }

    #[test]
    fn sites_open_on_their_links_and_state_lists_are_records() {
        let k = kits::find("sites").unwrap();
        let e = kits::expand_in(k, Some(&json!({})), "", false).unwrap();
        let view = json!({ "spec": e.args["spec"], "kit": { "id": "sites", "params": {} } });
        let f = form_of("sites", &view, &json!({}));
        let links = &f["fields"][0];
        assert_eq!((links["kind"].as_str(), links["key"].as_str()), (Some("links"), Some("params.links")));
        assert_eq!(links["value"].as_array().unwrap().len(), 4, "the drawn defaults are the rows to edit");
        assert_eq!(links["value"][0]["url"], "https://www.wikipedia.org");
        // Tasks keep their list in the state: a record list with its tick.
        let k = kits::find("tasks").unwrap();
        let e = kits::expand_in(k, Some(&json!({})), "", false).unwrap();
        let view = json!({ "acts": e.args["acts"], "kit": { "id": "tasks", "params": {} } });
        let f = form_of("tasks", &view, &json!({ "tasks": [{ "text": "Milk", "done": true }] }));
        let rec = f["fields"].as_array().unwrap().iter().find(|x| x["kind"] == "records").unwrap();
        assert_eq!((rec["key"].as_str(), rec["field"].as_str(), rec["tick"].as_str()), (Some("state.tasks"), Some("text"), Some("done")));
        // A counter's count is a stepper; a stat's url is its source.
        let k = kits::find("counter").unwrap();
        let e = kits::expand_in(k, Some(&json!({})), "", false).unwrap();
        let f = form_of("c", &json!({ "acts": e.args["acts"], "kit": { "id": "counter", "params": {} } }), &json!({ "n": 3 }));
        assert!(f["fields"].as_array().unwrap().iter().any(|x| x["key"] == "state.n" && x["value"] == 3.0));
        let f = form_of("s", &json!({ "kit": { "id": "stat", "params": { "value": "1" } } }), &json!({}));
        assert!(f["fields"].as_array().unwrap().iter().any(|x| x["name"] == "url" && x["section"] == "source" && x["check"] == "url"));
    }

    #[test]
    fn an_agent_tile_offers_its_spec_and_its_source() {
        let view = json!({ "title": "Disk", "spec": { "type": "Text", "props": { "text": "{{free}}" } }, "source": { "command": "df -h /", "every": 60 } });
        let f = form_of("disk", &view, &json!({}));
        assert_eq!(f["kit"], Value::Null);
        assert_eq!(f["source"], json!({ "kind": "command", "text": "df -h /", "every": 60, "own": false }));
        assert!(f["spec"].as_str().unwrap().contains("\"Text\""));
        assert!(f["fields"].as_array().unwrap().is_empty());
    }

    #[test]
    fn addresses_and_titles_are_checked() {
        assert!(url_ok("https://news.ycombinator.com/x?y=1"));
        for bad in ["http://a.example", "https://", "https://localhost", "https://a b.com", "javascript:alert(1)", "a.example"] {
            assert!(!url_ok(bad), "{bad}");
        }
        assert_eq!(patch_ops(&json!({ "title": "  " })).unwrap_err(), Failed::at("title", "A title, please"));
        assert_eq!(patch_ops(&json!({ "plate": "red" })).unwrap_err().field, "plate");
        assert_eq!(patch_ops(&json!({ "spec": "{ nope" })).unwrap_err().field, "spec");
        let form = json!({ "fields": [{ "name": "links", "key": "params.links", "kind": "links", "check": "" }] });
        let bad = json!({ "links": [{ "label": "A", "url": "https://a.example" }, { "label": "B", "url": "ftp://b" }] });
        assert_eq!(check_params(&form, bad.as_object().unwrap()).unwrap_err().field, "params.links.1.url");
        let bad = json!({ "links": [{ "label": " ", "url": "https://a.example" }] });
        assert_eq!(check_params(&form, bad.as_object().unwrap()).unwrap_err().field, "params.links.0.label");
        // An emptied param goes back to the kit's own default.
        assert_eq!(patch_ops(&json!({ "params": { "links": [] } })).unwrap(), vec![json!({ "op": "remove", "path": "/params/links" })]);
    }

    struct Home {
        _env: std::sync::MutexGuard<'static, ()>,
        root: PathBuf,
    }

    impl Drop for Home {
        fn drop(&mut self) {
            std::env::remove_var("OS_ARTIFACTS");
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn home(name: &str) -> Home {
        let env = crate::paths::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("os-mcp-tileform-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("artifacts")).unwrap();
        std::env::set_var("OS_ARTIFACTS", root.join("artifacts"));
        Home { _env: env, root }
    }

    fn place_kit(id: &str, kit: &str, params: Value) {
        let call = json!({ "id": id, "kit": kit, "params": params });
        let p = kits::prepare(&call).unwrap();
        crate::tiles::write(&p).unwrap();
    }

    fn versions(id: &str) -> usize {
        std::fs::read_dir(artifact::dir(id).join("history")).map_or(0, |d| d.count())
    }

    /// The eye-rest timer's minutes are a number in the edit sheet, and a new number is the timer's.
    #[test]
    fn the_eye_rest_minutes_are_edited_in_the_sheet() {
        let _h = home("eyerest");
        place_kit("eye-rest", "brew", json!({ "minutes": 20, "label": "Eye rest" }));
        let f = form("eye-rest").unwrap();
        let minutes = f["fields"].as_array().unwrap().iter().find(|x| x["name"] == "minutes").cloned().expect("a minutes field");
        assert_eq!((minutes["kind"].as_str(), minutes["value"].as_f64()), (Some("num"), Some(20.0)));
        let p = edit(&json!({ "id": "eye-rest", "params": { "minutes": 3, "label": "Eye rest" }, "preview": true })).unwrap();
        let spec = p["view"]["spec"].to_string();
        assert!(spec.contains("=now + 180"), "three minutes on the start key: {spec}");
        assert!(spec.contains(": 3}}"), "three minutes on the face: {spec}");
        edit(&json!({ "id": "eye-rest", "params": { "minutes": 3, "label": "Eye rest" } })).unwrap();
        assert_eq!(form("eye-rest").unwrap()["fields"].as_array().unwrap().iter().find(|x| x["name"] == "minutes").unwrap()["value"], 3);
    }

    #[test]
    fn the_sites_list_round_trips_in_one_version() {
        let _h = home("sites");
        place_kit("sites", "sites", json!({}));
        let before = versions("sites");
        let mut links = form("sites").unwrap()["fields"][0]["value"].clone();
        let rows = links.as_array_mut().unwrap();
        // Edit, remove, add and reorder: all one save.
        rows[0]["label"] = json!("Wiki");
        rows.remove(1);
        rows.push(json!({ "label": "Mail", "url": "https://mail.example.com" }));
        rows.swap(0, 3);
        let sent = Value::Array(rows.clone());
        // The preview writes nothing.
        let p = edit(&json!({ "id": "sites", "params": { "links": sent }, "title": "My sites", "preview": true })).unwrap();
        assert_eq!(p["view"]["title"], "My sites");
        assert_eq!(p["view"]["spec"]["props"]["keys"][0]["label"], "Mail");
        assert_eq!(versions("sites"), before);
        assert_eq!(artifact::read_view("sites").unwrap()["title"], "Sites");
        let saved = edit(&json!({ "id": "sites", "params": { "links": sent }, "title": "My sites" })).unwrap();
        assert!(saved["saved"].as_u64().is_some());
        assert_eq!(versions("sites"), before + 1, "one save is one history version");
        let v = artifact::read_view("sites").unwrap();
        assert_eq!(v["title"], "My sites");
        assert_eq!(v["kit"]["params"]["links"], sent, "the kit keeps the rows the user made");
        let labels: Vec<&str> = v["spec"]["props"]["keys"].as_array().unwrap().iter().map(|k| k["label"].as_str().unwrap()).collect();
        // (The key's own words may be cut to fit; the order is what the rows said.)
        assert!(labels.len() == 4 && labels[0] == "Mail" && labels[1].starts_with("Hacker") && labels[2].starts_with("Intern") && labels[3] == "Wiki", "{labels:?}");
        // The form reads it back as it was saved.
        assert_eq!(form("sites").unwrap()["fields"][0]["value"], sent);
        // A bad address is refused at its row and nothing is written.
        let bad = json!([{ "label": "X", "url": "http://x.example" }]);
        assert_eq!(edit(&json!({ "id": "sites", "params": { "links": bad } })).unwrap_err().field, "params.links.0.url");
        assert_eq!(versions("sites"), before + 1);
        // Revert puts the tile back as it was before the save.
        crate::history::restore("sites", saved["saved"].as_u64().unwrap()).unwrap();
        assert_eq!(artifact::read_view("sites").unwrap()["title"], "Sites");
    }

    #[test]
    fn state_records_are_edited_like_tile_act_and_undone_with_their_version() {
        let _h = home("tasks");
        place_kit("todo", "tasks", json!({}));
        std::fs::write(artifact::state_path("todo"), r#"{"tasks":[{"text":"Milk","ts":1}]}"#).unwrap();
        let rows = json!([{ "text": "Bread\nnow", "done": true }, { "text": "Milk", "ts": 1 }]);
        let saved = edit(&json!({ "id": "todo", "state": { "tasks": rows } })).unwrap();
        let s = artifact::read_state("todo").unwrap();
        assert_eq!(s["tasks"][0]["text"], "Bread now", "cleaned as tile_act cleans");
        assert_eq!((s["tasks"][0]["done"].clone(), s["tasks"][1]["done"].clone(), s["tasks"][1]["ts"].clone()), (json!(true), json!(false), json!(1)));
        assert!(edit(&json!({ "id": "todo", "state": { "tasks": [{ "text": " " }] } })).unwrap_err().field.starts_with("state.tasks.0"));
        assert!(edit(&json!({ "id": "todo", "state": { "secret": 1 } })).is_err(), "only what the form offers");
        crate::history::restore("todo", saved["saved"].as_u64().unwrap()).unwrap();
        assert_eq!(artifact::read_state("todo").unwrap()["tasks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn an_agent_command_changed_by_hand_is_not_trusted() {
        let _h = home("cmd");
        let p = crate::tiles::prepare(&json!({ "id": "disk", "title": "Disk", "spec": { "type": "Metric", "props": { "key": "m", "label": "Free", "value": "{{free}}" } },
            "source": { "command": "echo '{\"free\": 1}'", "every": 60 } }))
        .unwrap();
        crate::tiles::write(&p).unwrap();
        edit(&json!({ "id": "disk", "source": { "command": "echo '{\"free\": 2}'", "every": 60 } })).unwrap();
        let v = artifact::read_view("disk").unwrap();
        assert_eq!(v["source"]["command"], "echo '{\"free\": 2}'");
        assert!(!crate::paths::approved_commands().iter().any(|c| c.contains("free\\\": 2") || c.contains("\"free\": 2")), "the shell asks before it runs");
        // A broken spec is refused at the spec.
        assert_eq!(edit(&json!({ "id": "disk", "spec": "{\"type\": \"Nope\"}" })).unwrap_err().field, "spec");
    }
}

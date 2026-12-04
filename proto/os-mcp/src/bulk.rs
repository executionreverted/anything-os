//! Bulk chores: select, retire, restore_batch, edit_many, render_many and append_item.
//! One call covers many tiles; the single-tile tools stay for one-off changes.
use crate::artifact::{self, all_views, layout_path};
use crate::fsops::{read_json, write_json};
use crate::paths::{attic_dir, now_secs};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::tiles::{self, SIZES};
use crate::{attic, history, provenance};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

const BULK_RULE: &str = "For any chore over more than one tile use these bulk tools; never call remove_ui in a loop.";
const WEEK: u64 = 7 * 86_400;
const MAX_RENDER: usize = 8;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "select",
        describe: || {
            format!(
                "Returns the ids matching a selector, with title, kind, size and age, without changing anything. \
                 Use it to check a selector before a big change. {} \
                 Selector: {{ids: [...]}} or any of {{all: true, except: [...], older_than_days: N, stale: true, \
                 title_matches: text, kind: tile|deck}}.",
                BULK_RULE
            )
        },
        schema: || object(json!({ "selector": selector_schema() }), &["selector"]),
        run: select,
    },
    Tool {
        name: "retire",
        describe: || {
            format!(
                "Moves every tile matching a selector to the attic as one batch (restorable for 7 days), with a \
                 manifest that remembers their old layout positions and sizes. {} Use restore_batch to undo the \
                 whole batch.",
                BULK_RULE
            )
        },
        schema: || {
            object(
                json!({
                    "selector": selector_schema(),
                    "reason": { "type": "string", "description": "short reason stored in the attic manifests" }
                }),
                &["selector"],
            )
        },
        run: retire,
    },
    Tool {
        name: "restore_batch",
        describe: || {
            format!(
                "Restores every tile of a retire batch to its original path and puts the ids back into the layout at \
                 their old positions and sizes. Entries whose original path already exists are skipped and reported. \
                 Restore a whole batch in one call instead of calling restore in a loop. Use {{last: true}} for the \
                 newest batch. {}",
                BULK_RULE
            )
        },
        schema: || {
            object(
                json!({
                    "batch": { "type": "string", "description": "batch name from retire, e.g. retire-20261203-1405" },
                    "last": { "type": "boolean", "description": "true: restore the newest batch" }
                }),
                &[],
            )
        },
        run: restore_batch,
    },
    Tool {
        name: "edit_many",
        describe: || {
            format!(
                "Changes size, title or tone on every tile matching a selector in one call, keeping the rest of each \
                 view.json intact. title is allowed only when the selector hits exactly one tile. {} Use it instead \
                 of calling render_ui again just to resize or retitle.",
                BULK_RULE
            )
        },
        schema: || {
            object(
                json!({
                    "selector": selector_schema(),
                    "set": {
                        "type": "object",
                        "description": "fields to change on every selected tile",
                        "properties": {
                            "size": { "type": "string", "enum": SIZES },
                            "title": { "type": "string", "description": "only when exactly one tile is selected" },
                            "tone": { "type": "string", "enum": ["default", "inverse"], "description": "inverse ranks the tile as notable; every tile keeps the one panel colour" }
                        }
                    }
                }),
                &["selector", "set"],
            )
        },
        run: edit_many,
    },
    Tool {
        name: "render_many",
        describe: || {
            format!(
                "The whole job for a dashboard or any set of tiles: up to 8 tiles in one call, each with the arguments \
                 of render_ui (see its description). It validates every tile, probes each source, writes them and \
                 places them, and answers once: per tile FIXED and LINT lines, then the desktop map. That result is \
                 the review: no preview or list_ui after it. If any tile is invalid nothing is written and every error \
                 comes back with its index. {}",
                BULK_RULE
            )
        },
        schema: || {
            object(
                json!({
                    "tiles": {
                        "type": "array",
                        "maxItems": MAX_RENDER,
                        "items": { "type": "object", "description": "render_ui arguments: id, title, size, recipe+fields or spec, views (the other three of the FOUR SIZES), source, actions, ..." }
                    }
                }),
                &["tiles"],
            )
        },
        run: render_many,
    },
    Tool {
        name: "append_item",
        describe: || {
            format!(
                "Appends one row to a List, KeyValue or Table in a tile's view.json without re-sending the whole spec. \
                 path is a JSON pointer to that element (default: the first List); item is a string for a List, \
                 {{key, value}} for a KeyValue or [cells] for a Table. {}",
                BULK_RULE
            )
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string" },
                    "path": { "type": "string", "description": "JSON pointer to the list-like element (default: first List)" },
                    "item": { "description": "string, {key, value} or [cells]" }
                }),
                &["id", "item"],
            )
        },
        run: append_item,
    },
];

fn selector_schema() -> Value {
    json!({
        "type": "object",
        "description": "ids alone, or any combination of filters; os-* tiles are never selected",
        "properties": {
            "ids": { "type": "array", "items": { "type": "string" }, "description": "exact ids; use alone" },
            "all": { "type": "boolean", "description": "every agent tile (combine with the filters below)" },
            "except": { "type": "array", "items": { "type": "string" }, "description": "ids to leave out" },
            "older_than_days": { "type": "integer", "minimum": 0 },
            "stale": { "type": "boolean", "description": "live data older than 3x its every (or failed), or a static tile untouched for 7 days" },
            "title_matches": { "type": "string", "description": "case-insensitive substring, Turkish-aware" },
            "kind": { "type": "string", "enum": ["tile", "deck"] }
        }
    })
}

fn string_list(selector: &Value, key: &str) -> Result<Vec<String>, String> {
    match selector.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("selector.{key}: every id must be a string")))
            .collect(),
        Some(_) => Err(format!("selector.{key}: an array of ids")),
    }
}

fn boolean(selector: &Value, key: &str) -> Result<bool, String> {
    match selector.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(format!("selector.{key}: true or false, got {v}")),
    }
}

/// The selector's matching views, in desktop-id order (or the order of an explicit ids list).
fn select_views(selector: &Value) -> Result<Vec<(String, Value)>, String> {
    if !selector.is_object() {
        return Err("selector must be an object".into());
    }
    let ids_given = selector.get("ids").is_some();
    let filters = ["all", "except", "older_than_days", "stale", "title_matches", "kind"];
    if ids_given && filters.iter().any(|k| selector.get(*k).is_some()) {
        return Err("selector: use ids alone, or the filter form, not both".into());
    }
    let all = boolean(selector, "all")?;
    let stale = boolean(selector, "stale")?;
    let except = string_list(selector, "except")?;
    let older = match selector.get("older_than_days") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| format!("selector.older_than_days: whole days, got {v}"))?),
    };
    let title = match selector.get("title_matches") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(tr_lower(s)),
        Some(v) => return Err(format!("selector.title_matches: text, got {v}")),
    };
    let kind = match selector.get("kind") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.as_str() == "tile" || s.as_str() == "deck" => Some(s.clone()),
        Some(v) => return Err(format!("selector.kind: tile or deck, got {v}")),
    };
    if !ids_given && !all && except.is_empty() && older.is_none() && !stale && title.is_none() && kind.is_none() {
        return Err("selector: give ids, all:true, or at least one filter".into());
    }

    let excluded = |id: &str| except.iter().any(|e| e.as_str() == id);
    if ids_given {
        let ids = string_list(selector, "ids")?;
        let mut out: Vec<(String, Value)> = Vec::new();
        for id in ids {
            if excluded(&id) || out.iter().any(|(seen, _)| seen == &id) {
                continue;
            }
            if let Some(view) = artifact::read_view(&id) {
                out.push((id, view));
            }
        }
        return Ok(out);
    }

    let now = now_secs();
    let mut out = Vec::new();
    for (id, view) in all_views() {
        if excluded(&id) {
            continue;
        }
        let updated = view["updated"].as_u64().unwrap_or(0);
        if let Some(days) = older {
            if now.saturating_sub(updated) <= days.saturating_mul(86_400) {
                continue;
            }
        }
        if stale && !is_stale(&view, now) {
            continue;
        }
        if let Some(wanted) = &title {
            if !tr_lower(view["title"].as_str().unwrap_or("")).contains(wanted.as_str()) {
                continue;
            }
        }
        if let Some(wanted) = &kind {
            if view["kind"].as_str().unwrap_or("tile") != wanted.as_str() {
                continue;
            }
        }
        out.push((id, view));
    }
    Ok(out)
}

/// Turkish-aware lowercase for title matching: I -> ı and İ -> i before lowercasing.
fn tr_lower(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'I' => 'ı',
            'İ' => 'i',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Live data is stale after 3x its refresh interval (or on an explicit source error); a static tile after 7 days.
fn is_stale(view: &Value, now: u64) -> bool {
    let age = now.saturating_sub(view["updated"].as_u64().unwrap_or(0));
    match view.get("source").filter(|v| v.is_object()) {
        Some(source) => {
            let failed = source.get("error").map_or(false, |e| match e {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::String(s) => !s.trim().is_empty(),
                _ => true,
            });
            failed || age > (tiles::source_every(source) * 3).max(30)
        }
        None => age > WEEK,
    }
}

fn age_label(seconds: u64) -> String {
    if seconds < 60 {
        "just now".into()
    } else if seconds < 3_600 {
        format!("{} min ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} h ago", seconds / 3_600)
    } else {
        format!("{} d ago", seconds / 86_400)
    }
}

fn select(args: &Value) -> Outcome {
    let selector = opt(args, "selector").ok_or("selector is required")?;
    let views = select_views(selector)?;
    if views.is_empty() {
        return ok("No tiles match that selector.");
    }
    let now = now_secs();
    let rows: Vec<String> = views
        .iter()
        .map(|(id, view)| {
            let kind = view["kind"].as_str().unwrap_or("tile");
            let size = view["size"].as_str().unwrap_or("2x1");
            let title = view["title"].as_str().unwrap_or(id.as_str());
            let age = age_label(now.saturating_sub(view["updated"].as_u64().unwrap_or(0)));
            format!("- {id} : {title} ({kind}, {size}, updated {age})")
        })
        .collect();
    let label = if views.len() == 1 { "1 tile matches".to_string() } else { format!("{} tiles match", views.len()) };
    ok(format!("{label}:\n{}", rows.join("\n")))
}

fn stamp(secs: u64) -> String {
    // Unix seconds to UTC YYYYMMDD-HHMM, without a date crate.
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}", rem / 3_600, (rem % 3_600) / 60)
}

fn retire(args: &Value) -> Outcome {
    let selector = opt(args, "selector").ok_or("selector is required")?;
    let views = select_views(selector)?;
    if views.is_empty() {
        return ok("No tiles match that selector; nothing was retired.");
    }
    let reason = match arg(args, "reason") {
        "" => "retired by the agent",
        r => r,
    };
    let now = now_secs();
    let batch = format!("retire-{}", stamp(now));
    let current = read_json(&layout_path()).unwrap_or_else(|| json!({ "order": [], "sizes": {} }));
    let order = current["order"].as_array().cloned().unwrap_or_default();
    let mut positions = Map::new();
    let mut sizes = Map::new();
    for (id, view) in &views {
        if let Some(position) = order.iter().position(|v| v.as_str() == Some(id.as_str())) {
            positions.insert(id.clone(), json!(position));
        }
        let size = current["sizes"].get(id.as_str()).and_then(Value::as_str).or_else(|| view["size"].as_str()).unwrap_or("2x1");
        sizes.insert(id.clone(), json!(size));
    }

    let mut ids = Vec::new();
    let mut entries = Vec::new();
    for (id, _) in &views {
        entries.push(attic::store(&artifact::dir(id), id, reason, false)?);
        ids.push(id.clone());
    }
    let manifest = json!({
        "batch": &batch,
        "ids": &ids,
        "entries": &entries,
        "layout": { "positions": positions, "sizes": sizes },
        "reason": reason
    });
    let short = format!("{:06x}", now & 0xff_ffff);
    let mut dir = attic_dir().join(format!("{now}-batch-{short}"));
    let mut n = 2;
    while dir.exists() {
        dir = attic_dir().join(format!("{now}-batch-{short}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    write_json(&dir.join(".batch.json"), &manifest)?;

    let mut layout = current;
    let kept: Vec<Value> = layout["order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.as_str().map_or(true, |id| !ids.iter().any(|gone| gone.as_str() == id)))
        .cloned()
        .collect();
    layout["order"] = json!(kept);
    if let Some(sizes) = layout["sizes"].as_object_mut() {
        for id in &ids {
            sizes.remove(id.as_str());
        }
    }
    write_json(&layout_path(), &layout)?;

    ok(format!(
        "Retired {} tiles to the attic as batch {batch} (restorable for 7 days): {}.",
        ids.len(),
        ids.join(", ")
    ))
}

fn all_batches() -> Vec<(PathBuf, Value)> {
    let mut batches: Vec<(PathBuf, Value)> = std::fs::read_dir(attic_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let manifest = read_json(&path.join(".batch.json"))?;
            Some((path, manifest))
        })
        .collect();
    batches.sort_by(|a, b| {
        a.1["batch"]
            .as_str()
            .unwrap_or("")
            .cmp(b.1["batch"].as_str().unwrap_or(""))
            .then_with(|| a.0.cmp(&b.0))
    });
    batches
}

fn find_batch(name: &str) -> Option<(PathBuf, Value)> {
    all_batches().into_iter().filter(|(_, m)| m["batch"].as_str() == Some(name)).last()
}

fn batch_names() -> Vec<String> {
    all_batches()
        .into_iter()
        .map(|(_, m)| m["batch"].as_str().unwrap_or("").to_string())
        .collect()
}

fn restore_batch(args: &Value) -> Outcome {
    let name = arg(args, "batch");
    let last = match opt(args, "last") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(v) => return Err(format!("last: true or false, got {v}")),
    };
    if !name.is_empty() && last {
        return Err("give batch or last:true, not both".into());
    }
    let (dir, manifest) = if name.is_empty() && !last {
        return Err("give batch or last:true".into());
    } else if last {
        all_batches().pop().ok_or("There are no retire batches in the attic.")?
    } else {
        find_batch(name).ok_or_else(|| {
            let names = batch_names();
            format!("No batch named \"{name}\". Batches: {}", if names.is_empty() { "none".into() } else { names.join(", ") })
        })?
    };
    let batch = manifest["batch"].as_str().unwrap_or(name).to_string();
    let ids: Vec<String> = manifest["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let entries: Vec<String> = manifest["entries"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();

    let mut restored = Vec::new();
    let mut skipped = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let id = ids.get(i).cloned().unwrap_or_else(|| entry.clone());
        let Some(original) = attic::original_of(entry) else {
            skipped.push(format!("{id} (entry missing)"));
            continue;
        };
        if original.exists() {
            skipped.push(format!("{id} (already exists)"));
            continue;
        }
        attic::restore_entry(entry)?;
        restored.push(id);
    }

    if !restored.is_empty() {
        let mut layout = read_json(&layout_path()).unwrap_or_else(|| json!({ "order": [], "sizes": {} }));
        let positions = manifest["layout"]["positions"].as_object().cloned().unwrap_or_default();
        let stored_sizes = manifest["layout"]["sizes"].as_object().cloned().unwrap_or_default();
        let mut inserts: Vec<(usize, String)> = restored
            .iter()
            .map(|id| {
                let position = positions.get(id.as_str()).and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
                (position, id.clone())
            })
            .collect();
        inserts.sort_by_key(|(position, _)| *position);

        let mut order = layout["order"].as_array().cloned().unwrap_or_default();
        for (position, id) in inserts {
            if !order.iter().any(|v| v.as_str() == Some(id.as_str())) {
                let at = position.min(order.len());
                order.insert(at, Value::String(id));
            }
        }
        layout["order"] = json!(order);
        let mut sizes = layout["sizes"].as_object().cloned().unwrap_or_default();
        for id in &restored {
            if let Some(size) = stored_sizes.get(id.as_str()) {
                sizes.insert(id.clone(), size.clone());
            }
        }
        layout["sizes"] = Value::Object(sizes);
        write_json(&layout_path(), &layout)?;
    }

    let _ = std::fs::remove_dir_all(&dir);
    let mut text = if restored.is_empty() {
        format!("Nothing restored from batch {batch}.")
    } else {
        format!("Restored {} tiles from batch {batch}: {}.", restored.len(), restored.join(", "))
    };
    if !skipped.is_empty() {
        text.push_str(&format!(" Skipped: {}.", skipped.join(", ")));
    }
    ok(text)
}

fn edit_many(args: &Value) -> Outcome {
    let selector = opt(args, "selector").ok_or("selector is required")?;
    let set = opt(args, "set").and_then(Value::as_object).ok_or("set is an object {size, title, tone}")?;
    let size = match set.get("size") {
        None => None,
        Some(Value::String(s)) if SIZES.contains(&s.as_str()) => Some(s.clone()),
        Some(v) => return Err(format!("set.size: {v} is not one of {}", SIZES.join(", "))),
    };
    let tone = match set.get("tone") {
        None => None,
        Some(Value::String(s)) if s.as_str() == "default" || s.as_str() == "inverse" => Some(s.clone()),
        Some(v) => return Err(format!("set.tone: {v} is not default or inverse")),
    };
    let title = match set.get("title") {
        None => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(v) => return Err(format!("set.title: a non-empty string, got {v}")),
    };
    if size.is_none() && tone.is_none() && title.is_none() {
        return Err("set: give size, title or tone".into());
    }
    let views = select_views(selector)?;
    if views.is_empty() {
        return ok("No tiles match that selector; nothing changed.");
    }
    if title.is_some() && views.len() != 1 {
        return Err(format!("set.title needs exactly one selected tile; the selector hits {}.", views.len()));
    }

    let mut changed = Vec::new();
    for (id, mut view) in views {
        let mut what = Vec::new();
        if let Some(size) = &size {
            view["size"] = json!(size);
            what.push(format!("size {size}"));
        }
        if let Some(title) = &title {
            view["title"] = json!(title);
            what.push(format!("title \"{title}\""));
        }
        if let Some(tone) = &tone {
            if tone.as_str() == "default" {
                if let Some(obj) = view.as_object_mut() {
                    obj.remove("tone");
                }
            } else {
                view["tone"] = json!(tone);
            }
            what.push(format!("tone {tone}"));
        }
        view["updated"] = json!(now_secs());
        provenance::touch(&mut view);
        history::push(&id, "edited by edit_many")?;
        artifact::write_view(&id, &view)?;
        changed.push(format!("{id} ({})", what.join(", ")));
    }
    ok(format!("Edited {} tiles: {}.", changed.len(), changed.join("; ")))
}

fn render_many(args: &Value) -> Outcome {
    let specs = args.get("tiles").and_then(Value::as_array).ok_or("tiles is an array of render_ui arguments")?;
    if specs.is_empty() || specs.len() > MAX_RENDER {
        return Err(format!("tiles: give 1 to {} tiles", MAX_RENDER));
    }
    // Each tile probes its source once; the probes run side by side.
    let results: Vec<Result<tiles::Prepared, String>> = std::thread::scope(|s| {
        // A tile may be a kit call ({kit, params, id}) or a catalog entry ({entry}): it is expanded first (kits.rs).
        let handles: Vec<_> = specs
            .iter()
            .map(|t| s.spawn(move || if ["kit", "entry"].iter().any(|k| t.get(k).is_some_and(|v| !v.is_null())) { crate::kits::prepare(t) } else { tiles::prepare(t).map(|mut p| { p.four_sizes(); p }) }))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("the tile could not be prepared".into()))).collect()
    });
    let mut prepared = Vec::new();
    let mut errors = Vec::new();
    for (i, r) in results.into_iter().enumerate() {
        match r {
            Ok(p) => prepared.push(p),
            Err(e) => errors.push(format!("tiles[{i}]: {e}")),
        }
    }
    if errors.is_empty() {
        // Indices line up with the call's tiles only when every tile was prepared.
        // No count check per workspace: there is no tile limit.
        errors = tiles::batch_duplicates(&prepared);
    }
    if !errors.is_empty() {
        return Err(format!("Nothing was written; fix these and try again:\n{}", errors.join("\n")));
    }
    for p in &prepared {
        tiles::write(p)?;
    }
    // One result is the whole job: what each tile got, the desktop after the change, and that it is done.
    let mut text = format!("Rendered {} tiles:", prepared.len());
    for p in &prepared {
        text.push('\n');
        text.push_str(&p.summary());
    }
    let views: Vec<(&str, &Value)> = prepared.iter().map(|p| (p.id.as_str(), p.view())).collect();
    if let Some(map) = crate::layout::map_after_many(&views) {
        text.push('\n');
        text.push_str(&map);
    }
    crate::turnlog::rendered();
    text.push_str(
        "\nDone: every tile is written, linted and placed. No preview or list_ui is needed: reply to the user in one \
         line. Only a LINT that says a tile is broken (UNBOUND, SOURCE FAILED, TRUNCATED) is worth one more render_many \
         with just those tiles.\n",
    );
    text.push_str(&crate::lang::footer());
    ok(text)
}

/// The JSON pointer of the first List in the tree, depth first.
fn first_list(el: &Value, at: &str) -> Option<String> {
    if el["type"].as_str() == Some("List") {
        return Some(at.to_string());
    }
    for (i, child) in el["children"].as_array().into_iter().flatten().enumerate() {
        if let Some(found) = first_list(child, &format!("{at}/children/{i}")) {
            return Some(found);
        }
    }
    None
}

fn appendable(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "List" => Some(("items", "item")),
        "KeyValue" => Some(("items", "row")),
        "Table" => Some(("rows", "row")),
        _ => None,
    }
}

fn item_for(kind: &str, item: &Value) -> Result<Value, String> {
    match kind {
        "List" => item.as_str().map(|s| json!(s)).ok_or("a List item is a string".into()),
        "KeyValue" => {
            let key = item.get("key").filter(|v| v.is_string() || v.is_number());
            let value = item.get("value").filter(|v| v.is_string() || v.is_number());
            match (key, value) {
                (Some(key), Some(value)) => Ok(json!({ "key": key.clone(), "value": value.clone() })),
                _ => Err("a KeyValue item is {key, value} with text or number values".into()),
            }
        }
        "Table" => {
            let cells = item.as_array().ok_or("a Table item is an array of cells")?;
            if cells.iter().any(|c| !c.is_string() && !c.is_number()) {
                return Err("Table cells are strings or numbers".into());
            }
            Ok(Value::Array(cells.clone()))
        }
        other => Err(format!("{other} is not a list-like element (List, KeyValue or Table)")),
    }
}

fn append_item(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let mut view = artifact::read_view(id).ok_or_else(|| format!("There is no tile named \"{id}\"."))?;
    let item = args.get("item").cloned().ok_or("item is required")?;
    let path = args.get("path").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);

    let (ty, unit, pointer, total) = {
        let spec = view.get_mut("spec").ok_or_else(|| format!("\"{id}\" has no spec."))?;
        let pointer = match path {
            Some(path) => path,
            None => first_list(spec, "").ok_or("There is no List in the spec; pass path to a List, KeyValue or Table.")?,
        };
        let element = spec.pointer_mut(&pointer).ok_or_else(|| format!("path {pointer}: no element there"))?;
        let ty = element["type"].as_str().unwrap_or("").to_string();
        let (field, unit) = appendable(&ty).ok_or_else(|| format!("{ty} is not a list-like element (List, KeyValue or Table)"))?;
        let row = item_for(&ty, &item)?;
        let props = element.get_mut("props").and_then(Value::as_object_mut).ok_or_else(|| format!("{ty} has no props"))?;
        let rows = props.entry(field.to_string()).or_insert_with(|| json!([])).as_array_mut().ok_or_else(|| format!("{ty}.{field} is an array"))?;
        rows.push(row);
        (ty, unit, pointer, rows.len())
    };

    view["updated"] = json!(now_secs());
    provenance::touch(&mut view);
    history::push(id, "item appended by append_item")?;
    artifact::write_view(id, &view)?;
    let at = if pointer.is_empty() { "the root spec".to_string() } else { pointer };
    ok(format!("Appended one {unit} to {ty} at {at} in \"{id}\" ({total} total)."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::{Mutex, MutexGuard};

    static ENV: Mutex<()> = Mutex::new(());

    struct Sandbox {
        _env: MutexGuard<'static, ()>,
        root: PathBuf,
        old_home: Option<OsString>,
        old_artifacts: Option<OsString>,
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            match &self.old_home {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
            match &self.old_artifacts {
                Some(value) => std::env::set_var("OS_ARTIFACTS", value),
                None => std::env::remove_var("OS_ARTIFACTS"),
            }
        }
    }

    fn sandbox(name: &str) -> Sandbox {
        let env = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("os-mcp-bulk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("artifacts")).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        let old_home = std::env::var_os("HOME");
        let old_artifacts = std::env::var_os("OS_ARTIFACTS");
        std::env::set_var("HOME", root.join("home"));
        std::env::set_var("OS_ARTIFACTS", root.join("artifacts"));
        Sandbox { _env: env, root, old_home, old_artifacts }
    }

    fn view(id: &str, title: &str, updated: u64) -> Value {
        json!({
            "id": id,
            "kind": "tile",
            "title": title,
            "size": "2x1",
            "spec": { "type": "Text", "props": { "text": "x" } },
            "updated": updated
        })
    }

    fn put(view: &Value) {
        artifact::write_view(view["id"].as_str().unwrap(), view).unwrap();
    }

    fn ids(views: &[(String, Value)]) -> Vec<&str> {
        views.iter().map(|(id, _)| id.as_str()).collect()
    }

    #[test]
    fn selector_matches_filters() {
        let sandbox = sandbox("selector");
        let now = now_secs();
        put(&view("haberler", "İstanbul Haberleri", now));
        put(&view("eski", "ESKI", now - 10 * 86_400));
        let mut live = view("canli", "Canlı", now - 600);
        live["source"] = json!({ "url": "https://example.com/data", "every": 60 });
        put(&live);
        let mut deck = view("sunum", "Sunum", now);
        deck["kind"] = json!("deck");
        put(&deck);

        let all = select_views(&json!({ "all": true })).unwrap();
        let selected = ids(&all);
        assert!(selected.contains(&"haberler") && selected.contains(&"eski") && selected.contains(&"canli") && selected.contains(&"sunum"));

        let except = select_views(&json!({ "all": true, "except": ["haberler"] })).unwrap();
        assert_eq!(ids(&except), ["canli", "eski", "sunum"]);

        let older = select_views(&json!({ "older_than_days": 7 })).unwrap();
        assert_eq!(ids(&older), ["eski"]);

        let stale = select_views(&json!({ "stale": true })).unwrap();
        assert_eq!(ids(&stale), ["canli", "eski"]);

        let title = select_views(&json!({ "title_matches": "istanbul" })).unwrap();
        assert_eq!(ids(&title), ["haberler"]);

        let decks = select_views(&json!({ "kind": "deck" })).unwrap();
        assert_eq!(ids(&decks), ["sunum"]);

        assert!(sandbox.root.join("artifacts/haberler/view.json").exists());
    }

    #[test]
    fn retire_and_restore_batch_round_trip_keeps_layout() {
        let _sandbox = sandbox("retire");
        let now = now_secs();
        for id in ["alpha", "beta", "gamma"] {
            put(&view(id, id, now));
        }
        let layout = json!({
            "order": ["delta", "alpha", "beta", "gamma"],
            "sizes": { "alpha": "3x1", "beta": "2x2", "gamma": "1x1" }
        });
        write_json(&layout_path(), &layout).unwrap();

        let reply = retire(&json!({
            "selector": { "ids": ["alpha", "beta"] },
            "reason": "test cleanup"
        }))
        .unwrap();
        assert!(reply.text.contains("Retired 2 tiles to the attic as batch retire-"), "{}", reply.text);
        assert!(!artifact::view_path("alpha").exists());
        assert!(!artifact::view_path("beta").exists());

        let mut batches = all_batches();
        assert_eq!(batches.len(), 1);
        let (batch_dir, manifest) = batches.pop().unwrap();
        assert_eq!(manifest["ids"], json!(["alpha", "beta"]));
        assert_eq!(manifest["entries"].as_array().unwrap().len(), 2);
        assert_eq!(manifest["layout"]["positions"]["alpha"], json!(1));
        assert_eq!(manifest["layout"]["sizes"]["beta"], json!("2x2"));
        assert!(reply.text.contains(manifest["batch"].as_str().unwrap()));

        let after = read_json(&layout_path()).unwrap();
        assert_eq!(after["order"], json!(["delta", "gamma"]));
        assert!(after["sizes"].get("alpha").is_none());
        assert!(after["sizes"].get("beta").is_none());

        let restored = restore_batch(&json!({ "last": true })).unwrap();
        assert!(restored.text.contains("Restored 2 tiles from batch"), "{}", restored.text);
        assert!(artifact::view_path("alpha").exists());
        assert!(artifact::view_path("beta").exists());
        let after = read_json(&layout_path()).unwrap();
        assert_eq!(after["order"], json!(["delta", "alpha", "beta", "gamma"]));
        assert_eq!(after["sizes"]["alpha"], json!("3x1"));
        assert_eq!(after["sizes"]["beta"], json!("2x2"));
        assert_eq!(after["sizes"]["gamma"], json!("1x1"));
        assert!(!batch_dir.exists());
    }

    #[test]
    fn render_many_writes_nothing_when_any_tile_is_invalid() {
        let _sandbox = sandbox("render-many");
        let good = json!({
            "id": "good",
            "title": "Good",
            "spec": { "type": "Text", "props": { "text": "ok" } }
        });
        let bad = json!({ "id": "bad", "title": "Bad", "spec": { "type": "Nope" } });
        let err = match render_many(&json!({ "tiles": [good.clone(), bad] })) {
            Err(e) => e,
            Ok(_) => panic!("an invalid tile must make render_many fail"),
        };
        assert!(err.contains("Nothing was written"), "{err}");
        assert!(err.contains("tiles[1]"), "{err}");
        assert!(!artifact::view_path("good").exists());

        let reply = render_many(&json!({ "tiles": [good] })).unwrap();
        assert!(reply.text.contains("Rendered 1 tiles"), "{}", reply.text);
        assert!(artifact::view_path("good").exists());
    }

    #[test]
    fn render_many_answers_once_with_every_tile_and_a_done_line() {
        let _sandbox = sandbox("render-many-summary");
        let note = json!({ "id": "Not Defteri", "title": "Not", "spec": { "type": "Input", "props": { "key": "n", "placeholder": "Yaz" } } });
        let todo = json!({ "id": "yap", "title": "Yapılacak", "recipe": "todo", "fields": { "items": ["Patch"] } });
        let text = render_many(&json!({ "tiles": [note, todo] })).unwrap().text;
        assert!(text.contains("Rendered 2 tiles:\n- not-defteri 2x1\n  FIXED: id \"Not Defteri\" -> not-defteri"), "{text}");
        assert!(text.contains("- yap ") && text.contains("Done: every tile is written"), "{text}");
    }

    #[test]
    fn an_agent_tile_shrinks_honestly_and_is_told_what_is_missing() {
        let _sandbox = sandbox("four-sizes");
        let l = json!({ "id": "disk", "title": "Disk", "size": "2x2", "source": { "command": "disk-usage --json", "every": 600 }, "spec": { "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Metric", "props": { "span": 6, "label": "Used", "value": "{{used}}", "unit": "GB" } },
                { "type": "KeyValue", "props": { "span": 6, "items": [{ "key": "Free", "value": "{{free}} GB" }, { "key": "Disk", "value": "{{disk}}" }] } }] },
            { "type": "Chart", "props": { "kind": "line", "data": "{{history|tail:30}}", "label": "Used", "unit": "GB" } }] } });
        let mut p = tiles::prepare(&l).unwrap();
        p.four_sizes();
        let views = p.view()["views"].as_object().unwrap();
        assert_eq!(views["1x1"]["type"], "Metric", "{views:?}");
        assert_eq!(views["2x1"]["children"][1]["type"], "Sparkline", "the hero and its trend: {views:?}");
        let line = p.summary();
        assert!(line.contains("views 1x1, 2x1 derived from the spec's hero"), "{line}");
        assert!(line.contains("VIEWS missing XL 4x2"), "{line}");
        // A kit tile keeps its own designs.
        let mut k = crate::kits::prepare(&json!({ "kit": "countdown", "params": { "to": "2027-06-01", "label": "Trip" } })).unwrap();
        let before = k.view().clone();
        k.four_sizes();
        assert_eq!(k.view(), &before);
    }

    #[test]
    fn decoration_is_not_a_tile() {
        let _sandbox = sandbox("decoration");
        let title_hero = json!({ "id": "araclar", "title": "Araçlar", "spec": { "type": "Stack", "children": [
            { "type": "Display", "props": { "value": "ARAÇ" } },
            { "type": "Checklist", "props": { "key": "c", "items": ["a"] } }] } });
        let err = tiles::prepare(&title_hero).err().unwrap();
        assert!(err.contains("spells the title"), "{err}");
        let ornaments = json!({ "id": "bloklar", "title": "Bloklar", "spec": { "type": "Pattern", "props": { "kind": "rings" } } });
        assert!(tiles::prepare(&ornaments).err().unwrap().contains("nothing to do"));
        // Labels over dot blocks are not a tool: "Tools" with nothing to press.
        let labels = json!({ "id": "tools", "title": "Tools", "size": "2x1", "spec": { "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "Utilities" } }, { "type": "Glyph", "props": { "bitmap": ["1111", "1001", "1001", "1111"] } },
            { "type": "Badge", "props": { "text": "Ready" } }] } });
        assert!(tiles::prepare(&labels).err().unwrap().contains("nothing to do"));
        // A keypad is a tool.
        let keypad = json!({ "id": "counter", "title": "Counter", "size": "1x1", "spec": { "type": "Keypad", "props": { "columns": 2, "keys": [
            { "label": "+1", "do": { "set": { "n": "=state.n + 1" } } }, { "label": "0", "do": { "clear": "n" } }] } } });
        assert!(tiles::prepare(&keypad).is_ok(), "{:?}", tiles::prepare(&keypad).err());
        // A number in a Display is data, and a Display that is not the title stays.
        let ok = json!({ "id": "puan", "title": "Puan", "spec": { "type": "Display", "props": { "value": "42", "est": true } } });
        assert!(tiles::prepare(&ok).is_ok());
    }

    #[test]
    fn append_item_adds_a_row_to_the_first_list() {
        let _sandbox = sandbox("append-item");
        let now = now_secs();
        let item = json!({
            "id": "gorevler",
            "kind": "tile",
            "title": "Görevler",
            "size": "2x2",
            "updated": now - 5,
            "spec": {
                "type": "Stack",
                "children": [
                    { "type": "Text", "props": { "text": "Bugün" } },
                    { "type": "List", "props": { "items": ["bir"] } }
                ]
            }
        });
        put(&item);

        let reply = append_item(&json!({ "id": "gorevler", "item": "iki" })).unwrap();
        assert!(reply.text.contains("List"), "{}", reply.text);
        let stored = artifact::read_view("gorevler").unwrap();
        assert_eq!(stored["spec"]["children"][1]["props"]["items"], json!(["bir", "iki"]));
        assert!(stored["updated"].as_u64().unwrap() >= now);
    }

    #[test]
    fn a_second_tile_of_the_same_thing_is_refused() {
        let _sandbox = sandbox("duplicates");
        let clock = json!({ "id": "saat", "title": "Saat", "recipe": "clock", "size": "2x2" });
        // A clock of another workspace is on another desktop.
        put(&json!({ "id": "ws-fun-saat", "kind": "tile", "title": "Saat", "size": "2x1", "workspace": "fun", "recipe": "clock", "spec": {} }));
        assert!(tiles::prepare(&clock).is_ok());
        // A clock written as a spec before recipes were recorded is recognised.
        put(&json!({ "id": "eski-saat", "kind": "tile", "title": "Saat", "size": "2x1",
            "spec": { "type": "Display", "props": { "key": "time", "label": "{{clock|day}}", "value": "{{clock|time}}" } } }));
        let refused = tiles::prepare(&clock).err().unwrap();
        assert!(refused.contains("render_ui id \"eski-saat\""), "{refused}");

        let note = |id: &str, text: &str| json!({ "id": id, "title": "Not", "recipe": "note", "fields": { "text": text } });
        tiles::place(tiles::prepare(&note("banka", "Call the bank before Friday.")).unwrap()).unwrap();
        assert_eq!(artifact::read_view("banka").unwrap()["recipe"], "note");
        let again = tiles::prepare(&note("banka-2", "Call the bank before Friday.")).err().unwrap();
        assert!(again.contains("render_ui id \"banka\""), "{again}");
        // Updating the tile itself and a note with other content are fine.
        assert!(tiles::prepare(&note("banka", "Call the bank on Monday.")).is_ok());
        assert!(tiles::prepare(&note("market", "Buy milk.")).is_ok());

        let batch = render_many(&json!({ "tiles": [note("a", "Buy milk."), note("b", "Buy milk.")] })).err().unwrap();
        assert!(batch.contains("tiles[1]: shows the same as tiles[0]"), "{batch}");
        assert!(artifact::read_view("a").is_none());
    }

    #[test]
    fn a_workspace_takes_any_number_of_tiles() {
        let sandbox = sandbox("no-cap");
        // An older defs.json still carries `max`; it is never a limit.
        let state = sandbox.root.join("home/.local/state/os/workspaces");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("defs.json"), json!({ "workspaces": [{ "name": "work", "index": 1, "tiles": { "policy": "agent", "max": 1 } }] }).to_string()).unwrap();
        for i in 0..3 {
            put(&json!({ "id": format!("ws-work-n{i}"), "kind": "tile", "title": format!("N{i}"), "size": "2x1", "workspace": "work", "spec": { "type": "Text", "props": { "text": "x" } } }));
        }
        let (ws, _) = crate::workspaces::check_render("ws-work-more", &json!({ "workspace": "work" })).unwrap();
        assert_eq!(ws.as_deref(), Some("work"));
        let note = |id: &str, text: &str| json!({ "id": id, "title": "Not", "recipe": "note", "workspace": "work", "fields": { "text": text } });
        render_many(&json!({ "tiles": [note("ws-work-a", "Buy milk."), note("ws-work-b", "Call the bank.")] })).unwrap();
        assert!(artifact::read_view("ws-work-a").is_some() && artifact::read_view("ws-work-b").is_some());
        assert!(crate::workspaces::check_render("x", &json!({ "workspace": "nowhere" })).is_err(), "an unknown workspace is still an error");
    }
}

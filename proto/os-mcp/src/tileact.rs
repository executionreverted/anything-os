//! tile_act: the agent runs one of a tile's own actions ("add a task", "tick milk", "note: ...") on the
//! tile's state, the way its keys do, so the state stays what the tile expects.
//!
//! A tile declares its actions in view.json `acts` (kits do it themselves; render_ui takes `acts` for an
//! agent's tile), by name, each with `about` (one line) and one of:
//! - `list`: an operation on a list of records in the state: {"list": "tasks", "op": "add" | "toggle" |
//!   "remove" | "clear_done", "field": "text", "check": "done"}. add takes the field as its argument;
//!   toggle and remove take `item`, matched against the field (the whole text first, then a part);
//! - `checklist`: the tile's Checklist elements (their items are in the spec, their ticks in the state
//!   by element key and item id): {"checklist": true, "op": "toggle" | "untick_all"};
//! - `do`: the tile's own state operations (os-genui ops.rs: set, toggle, append, remove, clear, submit,
//!   load) with declared `args` ({"text": "text", "n": "number", "on": "bool"}), read as `data.args.<name>`;
//! - `key`: a key of the tile's logic (os-logic `key(state, k)`), as if the user pressed it;
//! - `text`: a note the user writes (a string in the state, Markdown): {"text": "note", "op": "set" |
//!   "add" | "tick"}. set writes it over, add puts a line at its end, tick ticks or unticks the `- [ ]`
//!   task line that matches `item` (as a list's toggle finds it).
//!
//! Applying: the new state is computed here, the version the tile had (with its state) goes into its
//! history, then state.json and view.json are written in that order, the path render_ui's `state` takes:
//! the shell reloads both together and draws the change at once; the activity ledger and the tile
//! history make it one undo step (the version os-mcp pushed). Text arguments are the user's words through
//! the agent: untrusted, cut to TEXT_MAX, without control characters. An action never removes a tile.
use crate::artifact::{self, slug_ok};
use crate::fsops::write_json;
use crate::paths::now_secs;
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec::ops::{self, Op};
use serde_json::{json, Map, Value};

/// The longest text argument, in characters.
pub const TEXT_MAX: usize = 200;
/// Actions a tile may declare.
pub const ACTS_MAX: usize = 8;
/// Records a state list keeps (as ops.rs).
const LIST_MAX: usize = 500;
/// Items named in a reply that lists them.
const NAMED: usize = 8;

pub const TOOLS: &[Tool] = &[Tool {
    name: "tile_act",
    describe: || {
        "Runs one of a tile's own actions on its state, as its keys would: add a task, tick or remove one, set a \
         note, count one more. The desktop in [OS context] lists each tile's actions as name(args). When the user \
         says something that belongs on a tile they have (a task, a plan, a number to track), use its action \
         instead of a reply or a new tile, then say in a few words what you did. toggle and remove find the item \
         by its text. A checklist kit's new items go into its params (tile_patch); a tile without \
         actions is changed with tile_patch or render_ui. The user sees the change at once and can undo it."
            .into()
    },
    schema: || {
        object(
            json!({
                "id": { "type": "string", "description": "the tile's id" },
                "action": { "type": "string", "description": "one of the tile's actions" },
                "args": { "type": "object", "description": "the action's arguments, e.g. {\"text\": \"Call Ahmet\"} or {\"item\": \"milk\"}" },
                "note": { "type": "string", "description": NOTE_ARG }
            }),
            &["id", "action"],
        )
    },
    run: run,
},
Tool {
    name: "suggest",
    describe: || {
        "Leaves one suggestion for the user in the Queue (its DECIDE lane) instead of acting: a short question and          the action it would run, which the user accepts or dismisses there. For a heartbeat's note lines when you          are not sure the user wants it, e.g. text \"Add 'call Ahmet 18:00' as a reminder?\", tool remind, args          {\"at\": \"18:00\", \"text\": \"Call Ahmet\"}. tool is remind, day_note or tile_act; never message the          user about it."
            .into()
    },
    schema: || {
        object(
            json!({
                "text": { "type": "string", "description": "the question, one short line in the user's language" },
                "tool": { "type": "string", "enum": SUGGEST_TOOLS },
                "args": { "type": "object", "description": "the tool's arguments, as you would call it" },
                "note": { "type": "string", "description": NOTE_ARG }
            }),
            &["text", "tool", "args"],
        )
    },
    run: suggest,
}];

/// The `note` argument of the tools a heartbeat uses on a note's lines.
pub const NOTE_ARG: &str = "the id of the note tile this came from (a heartbeat's NOTES item): the tile then shows a small tag of what      you did, which the user can tap to undo";

/// The tools a suggestion may run when the user accepts it.
pub const SUGGEST_TOOLS: &[&str] = &["remind", "day_note", "tile_act"];
/// The longest suggestion line.
const SUGGEST_MAX: usize = 120;

/// The suggestion as the shell's `/suggest` line takes it.
pub fn suggestion(args: &Value) -> Result<Value, String> {
    let text = clean_text(arg(args, "text"));
    if text.is_empty() {
        return Err("text: the question, one short line".into());
    }
    let tool = arg(args, "tool").trim();
    if !SUGGEST_TOOLS.contains(&tool) {
        return Err(format!("tool: one of {}", SUGGEST_TOOLS.join(", ")));
    }
    let mut call = args.get("args").filter(|a| a.is_object()).cloned().ok_or("args: the tool's arguments, an object")?;
    // What the user accepts runs as written here; a long text is cut as tile_act would cut it.
    for v in call.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
        if let Some(s) = v.as_str() {
            *v = Value::String(clean_text(s));
        }
    }
    if tool == "tile_act" && (!slug_ok(call["id"].as_str().unwrap_or("")) || call["action"].as_str().is_none()) {
        return Err("args: tile_act takes {id, action, args}".into());
    }
    let note = arg(args, "note").trim();
    if !note.is_empty() && slug_ok(note) {
        call["note"] = json!(note);
    }
    Ok(json!({ "text": text.chars().take(SUGGEST_MAX).collect::<String>(), "tool": tool, "args": call }))
}

fn suggest(args: &Value) -> Outcome {
    let s = suggestion(args)?;
    crate::inbox::send(&format!("/suggest {s}"))?;
    ok("Left the suggestion in the Queue; the user accepts or dismisses it there. Say nothing about it.")
}

/// An argument's kind.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Number,
    Bool,
}

fn kind(s: &str) -> Option<Kind> {
    match s {
        "text" => Some(Kind::Text),
        "number" => Some(Kind::Number),
        "bool" => Some(Kind::Bool),
        _ => None,
    }
}

const LIST_OPS: &[&str] = &["add", "toggle", "remove", "clear_done"];
const TEXT_OPS: &[&str] = &["set", "add", "tick"];
/// The longest note text an action leaves (characters): older lines go first.
const NOTE_MAX: usize = 20_000;

/// Checks a tile's `acts` against its program's keys and makes each carry its `args` explicitly (a list
/// operation's are implied), so the shell can list them without knowing the kinds.
pub fn check(acts: &Value, keys: &[String]) -> Result<Value, String> {
    let given = acts.as_object().ok_or("acts: an object of name -> {about, list | do | key}")?;
    if given.len() > ACTS_MAX {
        return Err(format!("acts: at most {ACTS_MAX}"));
    }
    let mut out = Map::new();
    for (name, a) in given {
        let at = format!("acts.{name}");
        if name.is_empty() || name.len() > 24 || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return Err(format!("{at}: a name of a-z, 0-9 and _ (at most 24)"));
        }
        let about = a["about"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or(format!("{at}.about: one line saying what it does"))?;
        let mut act = json!({ "about": about.chars().take(80).collect::<String>() });
        if let Some(key) = a.get("text") {
            let key = key.as_str().filter(|k| !k.is_empty()).ok_or(format!("{at}.text: the state key of the note"))?;
            let op = a["op"].as_str().filter(|o| TEXT_OPS.contains(o)).ok_or(format!("{at}.op: one of {}", TEXT_OPS.join(", ")))?;
            act["text"] = json!(key);
            act["op"] = json!(op);
            act["args"] = if op == "tick" { json!({ "item": "text" }) } else { json!({ "text": "text" }) };
            out.insert(name.clone(), act);
            continue;
        }
        if a.get("checklist").is_some() {
            let op = a["op"].as_str().filter(|o| ["toggle", "untick_all"].contains(o)).ok_or(format!("{at}.op: toggle or untick_all"))?;
            act["checklist"] = json!(true);
            act["op"] = json!(op);
            act["args"] = if op == "toggle" { json!({ "item": "text" }) } else { json!({}) };
            out.insert(name.clone(), act);
            continue;
        }
        match (a.get("list"), a.get("do"), a.get("key")) {
            (Some(list), None, None) => {
                let list = list.as_str().filter(|l| !l.is_empty()).ok_or(format!("{at}.list: the state key of the list"))?;
                let op = a["op"].as_str().filter(|o| LIST_OPS.contains(o)).ok_or(format!("{at}.op: one of {}", LIST_OPS.join(", ")))?;
                let field = a["field"].as_str().unwrap_or("text");
                let check = a["check"].as_str().unwrap_or("done");
                let args = match op {
                    "add" => json!({ field: "text" }),
                    "toggle" | "remove" => json!({ "item": "text" }),
                    _ => json!({}),
                };
                act["list"] = json!(list);
                act["op"] = json!(op);
                act["field"] = json!(field);
                act["check"] = json!(check);
                act["args"] = args;
            }
            (None, Some(ops_v), None) => {
                let parsed = ops::parse(ops_v).map_err(|e| format!("{at}.do: {e}"))?;
                if let Some(bad) = parsed.iter().find(|o| !state_only(o)) {
                    return Err(format!("{at}.do: only state operations (set, toggle, append, remove, clear, submit, load), not {bad:?}"));
                }
                let mut args = Map::new();
                for (k, v) in a["args"].as_object().into_iter().flatten() {
                    if v.as_str().and_then(kind).is_none() {
                        return Err(format!("{at}.args.{k}: text, number or bool"));
                    }
                    args.insert(k.clone(), v.clone());
                }
                act["do"] = ops_v.clone();
                act["args"] = Value::Object(args);
            }
            (None, None, Some(k)) => {
                let k = k.as_str().unwrap_or("");
                if !keys.iter().any(|x| x == k) {
                    return Err(format!("{at}.key: \"{k}\" is not one of the tile's keys ({})", keys.join(", ")));
                }
                act["key"] = json!(k);
                act["args"] = json!({});
            }
            _ => return Err(format!("{at}: give exactly one of list, do or key")),
        }
        out.insert(name.clone(), act);
    }
    Ok(Value::Object(out))
}

fn state_only(op: &Op) -> bool {
    matches!(op, Op::Set(_) | Op::Toggle(_) | Op::Append(..) | Op::Remove(..) | Op::Clear(_) | Op::Submit { .. } | Op::Load { .. })
}

/// The actions as the desktop context lists them: `add(text), toggle(item), clear_done`.
pub fn summary(acts: &Value) -> String {
    acts.as_object()
        .into_iter()
        .flatten()
        .map(|(name, a)| {
            let args: Vec<&str> = a["args"].as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
            if args.is_empty() { name.clone() } else { format!("{name}({})", args.join(", ")) }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A text argument made safe: one line, no control characters, at most TEXT_MAX characters.
pub fn clean_text(s: &str) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = one.split_whitespace().collect();
    words.join(" ").chars().take(TEXT_MAX).collect()
}

/// The arguments checked against the action's: each given, of its kind; text cleaned.
fn checked_args(act: &Value, given: Option<&Value>) -> Result<Map<String, Value>, String> {
    let given = match given {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err("args: an object".into()),
    };
    let mut out = Map::new();
    for (name, k) in act["args"].as_object().into_iter().flatten() {
        let v = given.get(name).ok_or_else(|| format!("args.{name} is required"))?;
        let v = match k.as_str().and_then(kind) {
            Some(Kind::Text) => {
                let t = clean_text(v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()).as_str());
                if t.is_empty() {
                    return Err(format!("args.{name}: some text"));
                }
                Value::String(t)
            }
            Some(Kind::Number) => match v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
                Some(n) if n.is_finite() && n.abs() <= 1e9 => json!(n),
                _ => return Err(format!("args.{name}: a number")),
            },
            Some(Kind::Bool) => Value::Bool(v.as_bool().ok_or_else(|| format!("args.{name}: true or false"))?),
            None => return Err(format!("args.{name}: unknown kind")),
        };
        out.insert(name.clone(), v);
    }
    Ok(out)
}

/// The index of the record whose `field` is `item`: the whole text (case aside) first, else the one
/// record containing it.
fn find(list: &[Value], field: &str, item: &str) -> Result<usize, String> {
    let text = |r: &Value| r.get(field).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default();
    let want = item.to_lowercase();
    let whole: Vec<usize> = (0..list.len()).filter(|i| text(&list[*i]).trim().to_lowercase() == want).collect();
    if let Some(i) = whole.first() {
        return Ok(*i);
    }
    let part: Vec<usize> = (0..list.len()).filter(|i| text(&list[*i]).to_lowercase().contains(&want)).collect();
    let names = |ids: &[usize]| ids.iter().take(NAMED).map(|i| format!("\"{}\"", text(&list[*i]))).collect::<Vec<_>>().join(", ");
    match part.len() {
        1 => Ok(part[0]),
        0 => {
            let all: Vec<usize> = (0..list.len()).collect();
            Err(if list.is_empty() { "the list is empty".into() } else { format!("no item matches \"{item}\"; the items: {}", names(&all)) })
        }
        _ => Err(format!("\"{item}\" matches several items ({}); give more of the text", names(&part))),
    }
}

/// Runs action `name` of a tile (`view`) on `state` with `args`: the new state and one line saying what
/// changed. `now` is unix seconds.
pub fn apply(view: &Value, state: &Value, name: &str, args: Option<&Value>, now: f64) -> Result<(Value, String), String> {
    let acts = view.get("acts").and_then(Value::as_object).ok_or("this tile has no actions")?;
    let act = acts.get(name).ok_or_else(|| format!("no action \"{name}\"; this tile has: {}", summary(&view["acts"])))?;
    let args = checked_args(act, args)?;
    let mut next = if state.is_object() { state.clone() } else { json!({}) };
    if act["checklist"] == json!(true) {
        return checklist(view, next, act["op"].as_str().unwrap_or(""), args.get("item").and_then(Value::as_str).unwrap_or(""));
    }
    if let Some(key) = act["text"].as_str() {
        let arg = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (note, line) = note_op(next[key].as_str().unwrap_or(""), act["op"].as_str().unwrap_or(""), &arg("text"), &arg("item"))?;
        next[key] = json!(note);
        return Ok((next, line));
    }
    if let Some(list) = act["list"].as_str() {
        let (field, check) = (act["field"].as_str().unwrap_or("text"), act["check"].as_str().unwrap_or("done"));
        if !next[list].is_array() {
            next[list] = json!([]);
        }
        let items = next[list].as_array_mut().ok_or("the list is not a list")?;
        let line = match act["op"].as_str().unwrap_or("") {
            "add" => {
                let text = args[field].as_str().unwrap_or("").to_string();
                items.push(json!({ field: text, "ts": now as i64 }));
                if items.len() > LIST_MAX {
                    items.remove(0);
                }
                format!("added \"{text}\"")
            }
            "toggle" => {
                let i = find(items, field, args["item"].as_str().unwrap_or(""))?;
                let on = !items[i].get(check).is_some_and(crate::spec::expr::truthy);
                items[i][check] = json!(on);
                format!("{} \"{}\"", if on { "ticked" } else { "unticked" }, items[i][field].as_str().unwrap_or(""))
            }
            "remove" => {
                let i = find(items, field, args["item"].as_str().unwrap_or(""))?;
                let gone = items.remove(i);
                format!("removed \"{}\"", gone[field].as_str().unwrap_or(""))
            }
            _ => {
                let before = items.len();
                items.retain(|r| !r.get(check).is_some_and(crate::spec::expr::truthy));
                format!("cleared {} done", before - items.len())
            }
        };
        let open = next[list].as_array().map_or(0, |l| l.iter().filter(|r| !r.get(check).is_some_and(crate::spec::expr::truthy)).count());
        return Ok((next, format!("{line} ({open} open)")));
    }
    let clock = ops::Clock { now, today: now - now.rem_euclid(86_400.0) };
    if let Some(k) = act["key"].as_str() {
        // A key with operations runs them; a key left to logic runs its `key` handler.
        let program = crate::spec::program::parse(view)?;
        if let Some((_, key_ops)) = program.keys.iter().find(|(x, o)| x == k && !o.is_empty()) {
            let effects = ops::apply(&mut next, key_ops, &Value::Null, clock)?;
            if !effects.is_empty() {
                return Err("this key does more than change the tile's state; press it on the tile".into());
            }
            return Ok((next, format!("pressed {k}")));
        }
        let src = view["logic"].as_str().ok_or("the tile has no logic for its key")?;
        let logic = os_logic::Logic::load(src)?;
        let next = logic.key(&next, k, now as u64)?;
        return Ok((next, format!("pressed {k}")));
    }
    let ops = ops::parse(&act["do"])?;
    let effects = ops::apply(&mut next, &ops, &json!({ "args": args }), clock)?;
    if !effects.is_empty() {
        return Err("this action does more than change the tile's state".into());
    }
    Ok((next, format!("ran {name}")))
}

/// A note action on the note's text: the new text and one line saying what changed.
fn note_op(note: &str, op: &str, text: &str, item: &str) -> Result<(String, String), String> {
    let keep = |mut s: String| {
        let over = s.chars().count().saturating_sub(NOTE_MAX);
        if over > 0 {
            let cut = s.char_indices().nth(over).map_or(s.len(), |(i, _)| i);
            let from = s[cut..].find('\n').map_or(cut, |n| cut + n + 1);
            s.drain(..from);
        }
        s
    };
    match op {
        "set" => Ok((keep(text.to_string()), format!("wrote the note ({} characters)", text.chars().count()))),
        "add" => {
            let mut s = note.to_string();
            if !s.is_empty() && !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str(text);
            Ok((keep(s), format!("added \"{text}\"")))
        }
        _ => {
            // The task lines: "- [ ] text" or "- [x] text" (any bullet, any indent).
            let lines: Vec<&str> = note.split('\n').collect();
            let tasks: Vec<(usize, Value)> = lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let t = l.trim_start();
                    let rest = ["- ", "* ", "+ "].iter().find_map(|b| t.strip_prefix(b))?;
                    let done = match rest.get(..3)? {
                        "[ ]" => false,
                        "[x]" | "[X]" => true,
                        _ => return None,
                    };
                    Some((i, json!({ "text": rest[3..].trim(), "done": done })))
                })
                .collect();
            if tasks.is_empty() {
                return Err("the note has no - [ ] task lines".into());
            }
            let rows: Vec<Value> = tasks.iter().map(|(_, r)| r.clone()).collect();
            let k = find(&rows, "text", item)?;
            let (at, row) = &tasks[k];
            let on = row["done"] != json!(true);
            let l = lines[*at];
            let open = l.find('[').unwrap_or(0);
            let ticked = format!("{}{}{}", &l[..open], if on { "[x]" } else { "[ ]" }, &l[open + 3..]);
            let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
            out[*at] = ticked;
            let left = rows.iter().enumerate().filter(|(i, r)| if *i == k { !on } else { r["done"] != json!(true) }).count();
            Ok((out.join("\n"), format!("{} \"{}\" ({left} open)", if on { "ticked" } else { "unticked" }, row["text"].as_str().unwrap_or(""))))
        }
    }
}

/// The Checklist items of a spec: (element key, item id, text, done by default).
fn checklist_items(spec: &Value) -> Vec<(String, String, String, bool)> {
    fn walk(v: &Value, out: &mut Vec<(String, String, String, bool)>) {
        match v {
            Value::Object(o) => {
                if o.get("type").and_then(Value::as_str) == Some("Checklist") {
                    let key = o["props"]["key"].as_str().unwrap_or("").to_string();
                    for it in o["props"]["items"].as_array().into_iter().flatten() {
                        let shown = |v: &Value| v.as_str().map(str::to_string).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() });
                        let (id, text, done) = match it {
                            Value::Object(i) => {
                                let text = shown(i.get("text").unwrap_or(&Value::Null));
                                let id = i.get("id").map(shown).filter(|s| !s.is_empty()).unwrap_or_else(|| text.clone());
                                (id, text, i.get("done").and_then(Value::as_bool).unwrap_or(false))
                            }
                            other => (shown(other), shown(other), false),
                        };
                        out.push((key.clone(), id, text, done));
                    }
                }
                o.values().for_each(|c| walk(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(spec, &mut out);
    out
}

/// A checklist action: tick or untick the item named `item`, or untick every item.
fn checklist(view: &Value, mut next: Value, op: &str, item: &str) -> Result<(Value, String), String> {
    let items = checklist_items(&view["spec"]);
    let done = |next: &Value, (key, id, _, d): &(String, String, String, bool)| next[key.as_str()][id.as_str()].as_bool().unwrap_or(*d);
    if op == "untick_all" {
        let n = items.iter().filter(|i| done(&next, i)).count();
        for (key, id, ..) in &items {
            if !next[key.as_str()].is_object() {
                next[key.as_str()] = json!({});
            }
            next[key.as_str()][id.as_str()] = json!(false);
        }
        return Ok((next, format!("unticked {n}")));
    }
    let rows: Vec<Value> = items.iter().map(|(_, _, t, _)| json!({ "text": t })).collect();
    let i = find(&rows, "text", item)?;
    let on = !done(&next, &items[i]);
    let (key, id, text, _) = &items[i];
    if !next[key.as_str()].is_object() {
        next[key.as_str()] = json!({});
    }
    next[key.as_str()][id.as_str()] = json!(on);
    let open = items.iter().filter(|it| !done(&next, it)).count();
    Ok((next, format!("{} \"{text}\" ({open} open)", if on { "ticked" } else { "unticked" })))
}

fn run(args: &Value) -> Outcome {
    let id = arg(args, "id").trim();
    let name = arg(args, "action").trim();
    if !slug_ok(id) {
        return Err(format!("\"{id}\" is not a tile id"));
    }
    let mut view = artifact::read_view(id).ok_or_else(|| format!("There is no tile named \"{id}\"."))?;
    if view["kind"].as_str().unwrap_or("tile") != "tile" {
        return Err(format!("\"{id}\" is a deck; tile_act works on tiles"));
    }
    let state = artifact::read_state(id).unwrap_or_else(|| json!({}));
    let (next, line) = apply(&view, &state, name, args.get("args"), now_secs() as f64)?;
    if next == state {
        return ok(format!("Nothing changed on \"{id}\": {line}."));
    }
    // The version it had (its state too) is the undo step; state.json goes first, then view.json, so the
    // shell reads both together.
    crate::history::push_with_state(id, &format!("tile_act {name}"))?;
    write_json(&artifact::state_path(id), &next)?;
    view["updated"] = json!(now_secs());
    artifact::write_view(id, &view)?;
    let title = view["title"].as_str().unwrap_or(id);
    ok(format!("Done on \"{title}\" ({id}): {line}. The user sees it now and can undo it."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks() -> Value {
        let acts = json!({
            "add": { "about": "add a task", "list": "tasks", "op": "add" },
            "toggle": { "about": "tick or untick a task", "list": "tasks", "op": "toggle" },
            "remove": { "about": "remove a task", "list": "tasks", "op": "remove" },
            "clear_done": { "about": "remove the ticked tasks", "list": "tasks", "op": "clear_done" }
        });
        json!({ "id": "todo-1", "kind": "tile", "acts": check(&acts, &[]).unwrap() })
    }

    #[test]
    fn list_actions_add_tick_find_and_clear() {
        let v = tasks();
        assert_eq!(summary(&v["acts"]), "add(text), clear_done, remove(item), toggle(item)");
        let (s, line) = apply(&v, &json!({}), "add", Some(&json!({ "text": "Buy milk" })), 100.0).unwrap();
        assert_eq!(s["tasks"], json!([{ "text": "Buy milk", "ts": 100 }]));
        assert_eq!(line, "added \"Buy milk\" (1 open)");
        let (s, _) = apply(&v, &s, "add", Some(&json!({ "text": "Call Ahmet at 18:00" })), 101.0).unwrap();
        let (s, line) = apply(&v, &s, "toggle", Some(&json!({ "item": "milk" })), 102.0).unwrap();
        assert_eq!((s["tasks"][0]["done"].clone(), line.as_str()), (json!(true), "ticked \"Buy milk\" (1 open)"));
        let err = apply(&v, &s, "toggle", Some(&json!({ "item": "bread" })), 0.0).unwrap_err();
        assert!(err.contains("no item matches \"bread\"") && err.contains("\"Buy milk\""), "{err}");
        let (s, line) = apply(&v, &s, "clear_done", None, 103.0).unwrap();
        assert_eq!((s["tasks"].as_array().unwrap().len(), line.as_str()), (1, "cleared 1 done (1 open)"));
        assert!(apply(&v, &s, "explode", None, 0.0).unwrap_err().contains("this tile has: add(text)"));
    }

    #[test]
    fn a_suggestion_is_checked() {
        let s = suggestion(&json!({ "text": "Add 'call Ahmet 18:00' as a reminder?", "tool": "remind", "args": { "at": "18:00", "text": "Call
Ahmet" }, "note": "sticky" })).unwrap();
        assert_eq!(s, json!({ "text": "Add 'call Ahmet 18:00' as a reminder?", "tool": "remind", "args": { "at": "18:00", "text": "Call Ahmet", "note": "sticky" } }));
        assert!(suggestion(&json!({ "text": "x", "tool": "run", "args": {} })).unwrap_err().contains("one of remind"));
        assert!(suggestion(&json!({ "text": "x", "tool": "tile_act", "args": { "id": "../x" } })).is_err());
        assert!(suggestion(&json!({ "text": " ", "tool": "remind", "args": {} })).is_err());
    }

    #[test]
    fn text_is_untrusted() {
        let v = tasks();
        let long = format!("a\nb\u{7}c {}", "x".repeat(500));
        let (s, _) = apply(&v, &json!({}), "add", Some(&json!({ "text": long })), 1.0).unwrap();
        let t = s["tasks"][0]["text"].as_str().unwrap();
        assert!(t.starts_with("a b c x") && t.chars().count() == TEXT_MAX && !t.contains('\n'), "{t}");
        assert!(apply(&v, &json!({}), "add", Some(&json!({ "text": " \n " })), 1.0).is_err(), "nothing to add");
        assert!(apply(&v, &json!({}), "add", None, 1.0).unwrap_err().contains("args.text is required"));
    }

    #[test]
    fn note_actions_write_add_and_tick_lines() {
        let acts = json!({
            "set": { "about": "write it over", "text": "note", "op": "set" },
            "add": { "about": "add a line", "text": "note", "op": "add" },
            "tick": { "about": "tick a task", "text": "note", "op": "tick" }
        });
        let v = json!({ "acts": check(&acts, &[]).unwrap() });
        assert_eq!(summary(&v["acts"]), "add(text), set(text), tick(item)");
        let note = "# Alışveriş\n- [ ] süt\n  - [x] çay\nnot: yarın";
        let (s, line) = apply(&v, &json!({ "note": note }), "add", Some(&json!({ "text": "Ahmet'i ara 18:00" })), 1.0).unwrap();
        assert_eq!(s["note"], format!("{note}\nAhmet'i ara 18:00"));
        assert_eq!(line, "added \"Ahmet'i ara 18:00\"");
        // A note that ends with a line break gets no empty line; an empty one starts with the line.
        assert_eq!(apply(&v, &json!({ "note": "a\n" }), "add", Some(&json!({ "text": "b" })), 1.0).unwrap().0["note"], "a\nb");
        assert_eq!(apply(&v, &json!({}), "add", Some(&json!({ "text": "b" })), 1.0).unwrap().0["note"], "b");
        // tick finds the task by its text and flips its box on its own line.
        let (s, line) = apply(&v, &json!({ "note": note }), "tick", Some(&json!({ "item": "SÜT" })), 1.0).unwrap();
        assert_eq!(s["note"], "# Alışveriş\n- [x] süt\n  - [x] çay\nnot: yarın");
        assert_eq!(line, "ticked \"süt\" (0 open)");
        let (s, _) = apply(&v, &s, "tick", Some(&json!({ "item": "çay" })), 1.0).unwrap();
        assert_eq!(s["note"], "# Alışveriş\n- [x] süt\n  - [ ] çay\nnot: yarın");
        assert!(apply(&v, &json!({ "note": "no tasks" }), "tick", Some(&json!({ "item": "x" })), 1.0).unwrap_err().contains("no - [ ] task"));
        let (s, _) = apply(&v, &json!({ "note": note, "other": 1 }), "set", Some(&json!({ "text": "fresh" })), 1.0).unwrap();
        assert_eq!(s, json!({ "note": "fresh", "other": 1 }));
        assert!(check(&json!({ "x": { "about": "a", "text": "note", "op": "wipe" } }), &[]).is_err());
    }

    #[test]
    fn do_and_key_actions() {
        let acts = json!({
            "set": { "about": "write the note", "args": { "text": "text" }, "do": [{ "set": { "note": "=data.args.text", "writing": false } }, { "clear": "draft" }] },
            "inc": { "about": "one more", "do": { "set": { "n": "=(state.n || 0) + 1" } } }
        });
        let v = json!({ "acts": check(&acts, &[]).unwrap() });
        assert_eq!(summary(&v["acts"]), "inc, set(text)");
        let (s, _) = apply(&v, &json!({ "note": "old", "draft": "x" }), "set", Some(&json!({ "text": "Call mom" })), 1.0).unwrap();
        assert_eq!(s, json!({ "note": "Call mom", "writing": false }));
        assert_eq!(apply(&v, &json!({ "n": 2 }), "inc", None, 1.0).unwrap().0["n"], 3);
        // Only state operations; keys must be the tile's.
        assert!(check(&json!({ "x": { "about": "a", "do": { "run": ["notify-send", "hi"] } } }), &[]).unwrap_err().contains("only state operations"));
        assert!(check(&json!({ "x": { "about": "a", "key": "q" } }), &["n".into()]).unwrap_err().contains("not one of the tile's keys"));
        assert!(check(&json!({ "Bad Name": { "about": "a", "key": "n" } }), &["n".into()]).is_err());
        let logic = "function key(s, k) if k == 'n' then s.gen = (s.gen or 0) + 1 end return s end";
        let v = json!({ "spec": { "type": "Checklist", "props": { "key": "todo", "items": ["Milk", { "id": "b", "text": "Bread", "done": true }] } },
            "acts": check(&json!({ "toggle": { "about": "tick", "checklist": true, "op": "toggle" }, "untick_all": { "about": "untick", "checklist": true, "op": "untick_all" } }), &[]).unwrap() });
        let (s, line) = apply(&v, &json!({}), "toggle", Some(&json!({ "item": "milk" })), 1.0).unwrap();
        assert_eq!((s.clone(), line.as_str()), (json!({ "todo": { "Milk": true } }), "ticked \"Milk\" (0 open)"));
        let (s, _) = apply(&v, &s, "toggle", Some(&json!({ "item": "bread" })), 1.0).unwrap();
        assert_eq!(s["todo"]["b"], false, "the spec's done is the default");
        assert_eq!(apply(&v, &s, "untick_all", None, 1.0).unwrap().0, json!({ "todo": { "Milk": false, "b": false } }));
        let v = json!({ "logic": logic, "acts": check(&json!({ "step": { "about": "one generation", "key": "n" } }), &["n".into()]).unwrap() });
        assert_eq!(apply(&v, &json!({}), "step", None, 1.0).unwrap().0["gen"], 1);
    }
}

//! Kits: parameterised small apps the agent asks for in one short call (`tile_kit {kit, params}`,
//! ~50-150 tokens) instead of writing a 1-3k token spec. A kit expands locally into ordinary render_ui
//! arguments (a spec in the existing component language, or a recipe with its fields, plus a source and
//! the first state), which then go through the same checks as any tile (tiles::prepare). The view keeps
//! `kit: {id, params}`, so tile_patch can change a param and expand the kit again, and tile_recall can
//! offer the same call later.
//!
//! Data kits keep their records in the tile state. When the collections source lands (os-collections),
//! they take an optional `collection` param.
use crate::draft::Draft;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::taste::dims;
use crate::tiles;
use serde_json::{json, Map, Value};

/// The tile catalog's widgets (catalog.rs): kits the user adds from the shell's catalog.
pub(crate) mod gallery;
/// The catalog's GitHub widgets (gh as a read-only source) and its AI agent widgets (os-mcp agent-state).
pub(crate) mod agents;
pub(crate) mod github;
/// The catalog's download widgets (yt-dlp, media.rs) and its artifacts widget (scrolls.rs).
pub(crate) mod library;
/// The second brain's tiles: the notes vault (recent, today's note, the graph).
pub(crate) mod notes;
/// Games that run on a Cells grid (every, keys, logic).
mod games;

/// A kit param's type: what the agent may send and the control the tile editor (tileform.rs) draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum P {
    Text,
    Num,
    /// Words, one per row.
    List,
    /// Links as rows of label and https:// address ([{label, url, icon?}]).
    Links,
    Choice(&'static [&'static str]),
}

pub(crate) struct Param {
    pub(crate) name: &'static str,
    pub(crate) kind: P,
    pub(crate) required: bool,
}

const fn p(name: &'static str, kind: P) -> Param {
    Param { name, kind, required: false }
}

const fn req(name: &'static str, kind: P) -> Param {
    Param { name, kind, required: true }
}

pub struct Kit {
    pub id: &'static str,
    about: &'static str,
    params: &'static [Param],
    /// The sizes the kit draws; the first is the default (a recipe kit lets its recipe choose).
    sizes: &'static [&'static str],
    build: fn(&Cx) -> Result<Value, String>,
}

impl Kit {
    /// The params, in the order the kit declares them (the tile editor's order).
    pub(crate) fn params(&self) -> &'static [Param] {
        self.params
    }

    /// The sizes it draws, its default first (empty: the recipe chooses).
    pub(crate) fn sizes(&self) -> &'static [&'static str] {
        self.sizes
    }
}

const TIMER_MODES: &[&str] = &["pomodoro", "countdown", "stopwatch"];
/// Unit pairs: (id, from unit, to unit, factor, offset): to = from * factor + offset.
const PAIRS: &[Pair] = &[
    ("km-mi", "km", "mi", 0.621371, 0.0),
    ("mi-km", "mi", "km", 1.609344, 0.0),
    ("kg-lb", "kg", "lb", 2.204623, 0.0),
    ("lb-kg", "lb", "kg", 0.453592, 0.0),
    ("c-f", "°C", "°F", 1.8, 32.0),
    ("f-c", "°F", "°C", 0.555556, -17.777778),
    ("m-ft", "m", "ft", 3.28084, 0.0),
    ("ft-m", "ft", "m", 0.3048, 0.0),
    ("cm-in", "cm", "in", 0.393701, 0.0),
    ("in-cm", "in", "cm", 2.54, 0.0),
    ("l-gal", "L", "gal", 0.264172, 0.0),
    ("gal-l", "gal", "L", 3.785412, 0.0),
];
const PAIR_IDS: &[&str] = &["km-mi", "mi-km", "kg-lb", "lb-kg", "c-f", "f-c", "m-ft", "ft-m", "cm-in", "in-cm", "l-gal", "gal-l"];

pub const KITS: &[Kit] = &[
    Kit { id: "checklist", about: "items to tick", params: &[req("items", P::List)], sizes: &[], build: checklist },
    Kit { id: "tasks", about: "to-dos to add, tick, edit, delete", params: &[p("placeholder", P::Text)], sizes: &[], build: tasks },
    Kit {
        id: "counter",
        about: "- + reset; goal",
        params: &[p("label", P::Text), p("step", P::Num), p("start", P::Num), p("goal", P::Num)],
        sizes: &["2x1", "2x2"],
        build: counter,
    },
    Kit {
        id: "timer",
        about: "mode pomodoro|countdown|stopwatch",
        params: &[p("mode", P::Choice(TIMER_MODES)), p("minutes", P::Num), p("label", P::Text)],
        sizes: &["2x1", "2x2"],
        build: timer,
    },
    Kit {
        id: "expenses",
        about: "amount and category form, the month by category, ledger; categories are the user's",
        params: &[p("categories", P::List), p("currency", P::Text), p("budget", P::Num), p("collection", P::Text)],
        sizes: &["2x2", "3x2", "2x1", "1x1"],
        build: expenses,
    },
    Kit { id: "habits", about: "one press marks a habit done today, its streak, today's tally", params: &[req("habits", P::List), p("collection", P::Text)], sizes: &["2x2", "2x1"], build: habits },
    Kit { id: "notes", about: "a page the user writes in place, Markdown (# heading, - [ ] task); note seeds it; file: each line appended to that file instead", params: &[p("note", P::Text), p("file", P::Text), p("placeholder", P::Text)], sizes: gallery::NOTEPAD_SIZES, build: notes },
    Kit { id: "countdown", about: "time left until to (ISO); from: when the wait began", params: &[req("to", P::Text), p("label", P::Text), p("done", P::Text), p("from", P::Text)], sizes: &[], build: countdown },
    Kit { id: "weather", about: "now and the next hours", params: &[req("lat", P::Num), req("lon", P::Num), p("place", P::Text)], sizes: &[], build: weather },
    Kit {
        id: "stat",
        about: "a number; url + value as a JSON path = live",
        params: &[req("value", P::Text), p("label", P::Text), p("unit", P::Text), p("icon", P::Text), p("url", P::Text), p("every", P::Num)],
        sizes: &[],
        build: stat,
    },
    Kit { id: "links", about: "keys opening [{label,url}] or urls", params: &[req("links", P::Links)], sizes: &["2x1", "3x1", "2x2"], build: links },
    Kit { id: "kanban", about: "cards with a status", params: &[p("columns", P::List), p("collection", P::Text)], sizes: &["2x2", "3x2", "2x1"], build: kanban },
    Kit { id: "reading", about: "titles, ticked when read", params: &[p("placeholder", P::Text), p("collection", P::Text)], sizes: &["2x2", "3x2", "2x1"], build: reading },
    Kit { id: "calculator", about: "keys, result and history; units and conversions (wide: a field for typed questions)", params: &[], sizes: &[], build: calculator },
    Kit { id: "converter", about: "pair km-mi|kg-lb|c-f|m-ft|cm-in|l-gal or reversed for one fixed pair; without pair the user picks the units", params: &[p("pair", P::Choice(PAIR_IDS))], sizes: &["2x1", "3x1", "2x2"], build: converter },
    Kit { id: "worldclock", about: "IANA zones (Europe/London)", params: &[req("zones", P::List), p("labels", P::List)], sizes: &["2x1", "3x1", "2x2"], build: worldclock },
    Kit { id: "nowplaying", about: "track and controls", params: &[p("player", P::Text)], sizes: &[], build: nowplaying },
    Kit { id: "sysmon", about: "cpu, memory, disk", params: &[], sizes: &[], build: sysmon },
    Kit { id: "feed", about: "items (list path) and key (text field) of a JSON url", params: &[req("url", P::Text), p("items", P::Text), p("key", P::Text), p("every", P::Num)], sizes: &[], build: feed },
    Kit { id: "clock", about: "the time, the next events beside it", params: &[], sizes: &["2x1", "1x1", "3x1", "2x2", "3x2"], build: clock },
    Kit { id: "snake", about: "the game on a dot grid; arrows play", params: &[], sizes: &["2x2", "3x2", "2x1"], build: games::snake },
    Kit { id: "life", about: "Game of Life on a dot grid; Space runs, a click draws", params: &[], sizes: &["2x2", "3x2", "2x1"], build: games::life },
];

/// Every kit: the agent's own and the catalog's widgets.
pub(crate) fn all() -> impl Iterator<Item = &'static Kit> {
    KITS.iter().chain(gallery::KITS).chain(github::KITS).chain(agents::KITS).chain(library::KITS).chain(notes::KITS)
}

pub fn find(id: &str) -> Result<&'static Kit, String> {
    let ids = || all().map(|k| k.id).collect::<Vec<_>>();
    let id = renamed(id);
    all()
        .find(|k| k.id == id)
        .or_else(|| crate::autofix::closest(id, ids()).and_then(|c| all().find(|k| k.id == c)))
        .ok_or_else(|| format!("unknown kit \"{id}\" ({})", ids().join(", ")))
}

/// Kits folded into another: the old name finds the kit that does it now (a tile made by `sticky` is
/// re-expanded as the notes page; its `note` state is the page's).
pub(crate) fn renamed(id: &str) -> &str {
    match id {
        "sticky" | "notepad" => "notes",
        other => other,
    }
}

/// Kits whose source is a shell command: composing a workspace allows url sources only, so the
/// composer is not offered them.
pub const COMMAND_KITS: &[&str] = &["worldclock", "sysmon"];

/// A kit whose source is a shell command (its own or a catalog widget's).
pub fn is_command(id: &str) -> bool {
    COMMAND_KITS.contains(&id) || gallery::COMMAND_KITS.contains(&id) || agents::IDS.contains(&id) || library::IDS.contains(&id)
}

/// The kits this server offers: all of them, or without the command kits while composing a workspace.
fn offered() -> impl Iterator<Item = &'static Kit> {
    let composer = crate::workspaces::composer();
    KITS.iter().filter(move |k| !(composer && is_command(k.id)))
}

/// One line per kit: id{params, * = required}: what it is.
pub fn catalog_text() -> String {
    offered()
        .map(|k| {
            // `collection` is said once in the description, not on every data kit.
            let ps: Vec<String> = k.params.iter().filter(|p| p.name != "collection").map(|p| format!("{}{}", p.name, if p.required { "*" } else { "" })).collect();
            format!("{}{{{}}}: {}", k.id, ps.join(","), k.about)
        })
        .chain(std::iter::once(gallery::line()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A kit's param names, `*` after a required one.
pub fn param_names(kit: &Kit) -> Vec<String> {
    kit.params.iter().map(|p| format!("{}{}", p.name, if p.required { "*" } else { "" })).collect()
}

/// What a kit builder reads: the checked params, the size and the UI language.
pub struct Cx {
    params: Map<String, Value>,
    size: String,
    tr: bool,
}

impl Cx {
    fn t(&self, en: &'static str, tr: &'static str) -> &'static str {
        if self.tr {
            tr
        } else {
            en
        }
    }

    fn text(&self, name: &str) -> Option<String> {
        match self.params.get(name)? {
            Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    fn text_or(&self, name: &str, en: &'static str, tr: &'static str) -> String {
        self.text(name).unwrap_or_else(|| self.t(en, tr).to_string())
    }

    fn num(&self, name: &str) -> Option<f64> {
        self.params.get(name)?.as_f64()
    }

    fn list(&self, name: &str) -> Vec<Value> {
        self.params.get(name).and_then(Value::as_array).cloned().unwrap_or_default()
    }

    fn words(&self, name: &str) -> Vec<String> {
        self.list(name).iter().filter_map(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect()
    }

    fn rows(&self) -> u32 {
        dims(&self.size).1
    }

    fn wide(&self) -> bool {
        dims(&self.size).0 >= 3
    }
}

/// Checks and coerces the params: unknown names go to the closest known one, a number written as text
/// becomes a number, a single value where a list is expected becomes a list of one.
fn check_params(kit: &Kit, given: Option<&Value>, notes: &mut Vec<String>) -> Result<Map<String, Value>, String> {
    let given = match given {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(other) => return Err(format!("params: an object of {} params, got {other}", kit.id)),
    };
    let names: Vec<&str> = kit.params.iter().map(|p| p.name).collect();
    let mut out = Map::new();
    for (k, v) in given {
        if v.is_null() {
            continue;
        }
        let name = if names.contains(&k.as_str()) {
            k.clone()
        } else if let Some(c) = crate::autofix::closest(&k, names.iter().copied()) {
            notes.push(format!("param {k}->{c}"));
            c.to_string()
        } else {
            return Err(format!("kit {}: no param \"{k}\" (params: {})", kit.id, if names.is_empty() { "none".into() } else { names.join(", ") }));
        };
        let param = kit.params.iter().find(|p| p.name == name).expect("a known param");
        let v = match (param.kind, v) {
            (P::Num, Value::String(s)) => match s.trim().parse::<f64>() {
                Ok(n) => json!(n),
                Err(_) => return Err(format!("kit {}: {name} is a number, got \"{s}\"", kit.id)),
            },
            (P::Num, v) if !v.is_number() => return Err(format!("kit {}: {name} is a number, got {v}", kit.id)),
            (P::List | P::Links, Value::String(s)) => {
                let parts: Vec<Value> = s.split([',', '\n']).map(str::trim).filter(|x| !x.is_empty()).map(|x| json!(x)).collect();
                Value::Array(parts)
            }
            (P::List | P::Links, v @ Value::Object(_)) => json!([v]),
            (P::List | P::Links, v) if !v.is_array() => return Err(format!("kit {}: {name} is a list, got {v}", kit.id)),
            (P::Choice(allowed), Value::String(s)) => match allowed.iter().find(|a| a.eq_ignore_ascii_case(s.trim())) {
                Some(a) => json!(a),
                None => return Err(format!("kit {}: {name} is one of {}, got \"{s}\"", kit.id, allowed.join(", "))),
            },
            (P::Text, Value::Bool(b)) => json!(b.to_string()),
            (_, v) => v,
        };
        out.insert(name, v);
    }
    let missing: Vec<&str> = kit.params.iter().filter(|p| p.required && !out.contains_key(p.name)).map(|p| p.name).collect();
    if !missing.is_empty() {
        return Err(format!("kit {} needs {}", kit.id, missing.join(", ")));
    }
    Ok(out)
}

/// The size a kit draws: the asked one when it has a design for it, else its first size.
fn kit_size(kit: &Kit, asked: &str, notes: &mut Vec<String>) -> String {
    let Some(first) = kit.sizes.first() else { return asked.to_string() };
    if asked.is_empty() {
        return first.to_string();
    }
    if kit.sizes.contains(&asked) {
        return asked.to_string();
    }
    let (c, r) = dims(asked);
    let near = kit.sizes.iter().min_by_key(|s| dims(s).0.abs_diff(c) + dims(s).1.abs_diff(r) * 2).unwrap_or(first);
    notes.push(format!("size {asked}->{near} (kit {} draws {})", kit.id, kit.sizes.join(", ")));
    near.to_string()
}

/// A kit call made concrete: render_ui arguments (without the id) and what was adjusted.
pub struct Expanded {
    pub args: Value,
    pub params: Map<String, Value>,
    pub notes: Vec<String>,
}

/// Expands `kit` with `params` at the asked size ("" for the kit's own). A kit's words are English
/// whatever the UI language: the agent translates a tile's text when it builds one for the user.
pub fn expand(kit: &Kit, params: Option<&Value>, size: &str) -> Result<Expanded, String> {
    expand_in(kit, params, size, false)
}

/// [`expand`] in a given UI language (`tr`: Turkish).
pub fn expand_in(kit: &Kit, params: Option<&Value>, size: &str, tr: bool) -> Result<Expanded, String> {
    let mut notes = Vec::new();
    let params = check_params(kit, params, &mut notes)?;
    let size = kit_size(kit, size, &mut notes);
    let cx = Cx { params: params.clone(), size: size.clone(), tr };
    let mut args = (kit.build)(&cx)?;
    // A kit's command is the OS's own template with checked params: the shell runs it without asking.
    if let Some(cmd) = args["source"]["command"].as_str() {
        crate::paths::trust_kit_command(cmd);
    }
    if args.get("size").is_none() && !size.is_empty() {
        args["size"] = json!(size);
    }
    Ok(Expanded { args, params, notes })
}

// ---------------------------------------------------------------------------------------------
// Building blocks (the same rhythm as recipes.rs: one gap, 12-column rows)
// ---------------------------------------------------------------------------------------------

const GAP: u32 = 16;

fn el(ty: &str, props: Value) -> Value {
    let mut p = props;
    if let Value::Object(m) = &mut p {
        m.retain(|_, v| !v.is_null() && v != "");
    }
    json!({ "type": ty, "props": p })
}

fn col(kids: Vec<Value>) -> Value {
    json!({ "type": "Stack", "props": { "direction": "vertical", "gap": GAP }, "children": kids })
}

fn row(kids: Vec<(u32, Value)>) -> Value {
    let kids: Vec<Value> = kids
        .into_iter()
        .map(|(span, mut k)| {
            k["props"]["span"] = json!(span);
            k
        })
        .collect();
    json!({ "type": "Grid", "props": { "columns": 12, "gap": GAP }, "children": kids })
}

fn recipe(name: &str, fields: Value) -> Value {
    json!({ "recipe": name, "fields": fields })
}

/// A number written without a trailing .0.
fn num_text(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// A JSON number without a trailing .0 for whole values.
fn int_or_float(n: f64) -> Value {
    if n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// Short words for a key: the label when it fits, its first word, else cut.
fn key_label(s: &str) -> String {
    if s.chars().count() <= 8 {
        return s.to_string();
    }
    match s.split_whitespace().next().filter(|w| w.chars().count() <= 8) {
        Some(w) => w.to_string(),
        None => format!("{}…", s.chars().take(7).collect::<String>()),
    }
}

/// Where a data kit keeps its records: a list in the tile state, or a collection (os-collections) when
/// the `collection` param names one; the collection is made with the kit's fields when the call runs.
struct Data {
    collection: Option<String>,
    list: String,
}

impl Data {
    fn new(cx: &Cx, own: &str) -> Data {
        let collection = cx
            .text("collection")
            .map(|c| c.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>())
            .filter(|c| !c.is_empty());
        Data { collection, list: own.to_string() }
    }

    /// A Form's `to`.
    fn to(&self) -> String {
        match &self.collection {
            Some(c) => format!("@{c}"),
            None => self.list.clone(),
        }
    }

    /// The records in an expression.
    fn rows(&self) -> String {
        match &self.collection {
            Some(_) => "data.records".into(),
            None => format!("state.{}", self.list),
        }
    }

    /// A Records element over them.
    fn records(&self, mut props: Value) -> Value {
        match &self.collection {
            Some(c) => {
                props["collection"] = json!(c);
                props["items"] = json!("{{records}}");
            }
            None => props["key"] = json!(self.list),
        }
        el("Records", props)
    }

    /// The tile's arguments with the collection's source and the schema to make: `fields` as
    /// collection_create takes them.
    fn finish(&self, mut args: Value, fields: Value) -> Value {
        if let Some(c) = &self.collection {
            args["source"] = json!({ "collection": c, "limit": 50 });
            args["_collection"] = json!({ "name": c, "fields": fields });
        }
        args
    }
}

/// Actions on a list of records for tile_act (tileact.rs): add (its `field`), toggle the `check` mark,
/// remove one, clear the marked ones. `what` names an item in the lines ("task").
pub(crate) fn list_acts(list: &str, field: &str, check: Option<&str>, what: &str) -> Value {
    let mut acts = json!({
        "add": { "about": format!("add a {what}"), "list": list, "op": "add", "field": field },
        "remove": { "about": format!("remove a {what}"), "list": list, "op": "remove", "field": field }
    });
    if let Some(c) = check {
        acts["toggle"] = json!({ "about": format!("tick or untick a {what}"), "list": list, "op": "toggle", "field": field, "check": c });
        acts["clear_done"] = json!({ "about": "remove the ticked ones", "list": list, "op": "clear_done", "check": c });
    }
    acts
}

/// Actions of a tile's Checklist elements for tile_act: tick or untick one, untick them all (new items
/// go into the kit's params, through tile_patch).
pub(crate) fn checklist_acts() -> Value {
    json!({
        "toggle": { "about": "tick or untick an item", "checklist": true, "op": "toggle" },
        "untick_all": { "about": "untick every item, to start again", "checklist": true, "op": "untick_all" }
    })
}

/// Actions of a count for tile_act: one more, one less, start over.
pub(crate) fn count_acts(step: f64, start: f64) -> Value {
    json!({
        "inc": { "about": "count one more", "do": { "set": { "n": format!("=(state.n || 0) + {}", num_text(step)) } } },
        "dec": { "about": "count one less", "do": { "set": { "n": format!("=(state.n || 0) - {}", num_text(step)) } } },
        "reset": { "about": "start over", "do": { "set": { "n": int_or_float(start) } } }
    })
}

// ---------------------------------------------------------------------------------------------
// Kits
// ---------------------------------------------------------------------------------------------

fn checklist(cx: &Cx) -> Result<Value, String> {
    let items = cx.list("items");
    if items.is_empty() {
        return Err("kit checklist: items, e.g. [\"Milk\", \"Bread\"]".into());
    }
    let items: Vec<Value> = items.into_iter().take(12).collect();
    // The tile is as big as the list: a one-row tile holds columns of 3 rows (20 px rows, 8 px gaps fill
    // its 76 px body), a 2x2 columns of 6 (fewer leave it half empty). One-row columns are balanced:
    // 4 items are 2 + 2, not 3 + 1.
    let n = items.len();
    let (size, columns) = match n {
        0..=3 => ("2x1", 1),
        4..=6 => ("2x1", 2),
        7..=9 => ("3x1", 3),
        _ => ("2x2", 2),
    };
    let per = if size == "2x2" { 6 } else { n.div_ceil(columns) };
    let lists: Vec<Value> = items
        .chunks(per)
        .enumerate()
        .map(|(i, part)| el("Checklist", json!({ "key": if i == 0 { "todo".to_string() } else { format!("todo-{}", i + 1) }, "items": part })))
        .collect();
    let spec = if lists.len() == 1 { lists.into_iter().next().unwrap_or(Value::Null) } else { row(lists.into_iter().map(|l| (12 / columns as u32, l)).collect()) };
    Ok(json!({ "title": cx.t("Checklist", "Liste"), "size": size, "spec": spec, "acts": checklist_acts() }))
}

fn tasks(cx: &Cx) -> Result<Value, String> {
    let mut out = recipe("tasks", json!({ "placeholder": cx.text("placeholder") }));
    out["title"] = json!(cx.t("Tasks", "Görevler"));
    out["acts"] = list_acts("tasks", "text", Some("done"), "task");
    Ok(out)
}

fn counter(cx: &Cx) -> Result<Value, String> {
    let step = cx.num("step").filter(|s| *s != 0.0).unwrap_or(1.0);
    let start = cx.num("start").unwrap_or(0.0);
    let label = cx.text_or("label", "Count", "Sayaç");
    // The title names what is counted; the hero is the number alone: a Metric beside the keys in one
    // row, a Display that takes the column's spare height in a tall tile.
    let hero = if cx.rows() == 1 { "Metric" } else { "Display" };
    let value = el(hero, json!({ "key": "count", "value": "{{= state.n || 0}}" }));
    let keys = el("Keypad", json!({ "key": "keys", "columns": 3, "keys": [
        { "label": "−", "do": { "set": { "n": format!("=(state.n || 0) - {}", num_text(step)) } } },
        { "label": "+", "do": { "set": { "n": format!("=(state.n || 0) + {}", num_text(step)) } } },
        { "label": cx.t("Reset", "Sıfırla"), "do": { "set": { "n": int_or_float(start) } } }
    ] }));
    let goal = cx.num("goal").filter(|g| *g > 0.0).map(|g| {
        el("Progress", json!({ "key": "goal", "label": format!("{} {}", cx.t("Goal", "Hedef"), num_text(g)), "style": "segments",
            "value": format!("{{{{= min(100, round((state.n || 0) * 100 / {}))}}}}", num_text(g)) }))
    });
    let spec = match (cx.rows(), goal) {
        (1, _) => row(vec![(5, value), (7, keys)]),
        (_, Some(g)) => col(vec![value, g, keys]),
        (_, None) => col(vec![value, keys]),
    };
    Ok(json!({ "title": label, "spec": spec, "state": { "n": int_or_float(start) }, "acts": count_acts(step, start) }))
}

fn timer(cx: &Cx) -> Result<Value, String> {
    let minutes = cx.num("minutes").filter(|m| *m > 0.0 && *m <= 1440.0).unwrap_or(25.0);
    let mode = cx.text("mode").unwrap_or_else(|| "pomodoro".into());
    if mode == "pomodoro" {
        let mut fields = json!({ "minutes": minutes });
        if let Some(l) = cx.text("label") {
            fields["label"] = json!(l);
        }
        return Ok(json!({ "title": cx.t("Focus", "Odak"), "recipe": "pomodoro", "fields": fields }));
    }
    let label = cx.text_or("label", if mode == "stopwatch" { "Stopwatch" } else { "Timer" }, if mode == "stopwatch" { "Kronometre" } else { "Zamanlayıcı" });
    let mins = int_or_float(minutes);
    let timer = if mode == "stopwatch" {
        // A tall tile takes laps while it runs and lists them under the keys.
        el("Timer", json!({ "key": "watch", "mode": "stopwatch", "laps": cx.rows() > 1 }))
    } else {
        // The minutes are the tile's own (a tall tile steps them; the edit sheet sets where they start).
        // Every size logs a finished run, so a tile made taller marks the day's runs under its keys.
        el("Timer", json!({ "key": "timer", "mode": "countdown", "seconds": format!("{{{{= (state.mins || {}) * 60}}}}", num_text(minutes)),
            "done": cx.t("Done", "Bitti"), "log": "runs",
            "on_done": [{ "notify": format!("{label}: {}", cx.t("time is up", "süre doldu")) }, { "append": "runs", "value": "=now" }] }))
    };
    // A tall countdown: the time, its keys and today's runs, and the minutes stepped under them.
    let spec = if cx.rows() == 1 || mode == "stopwatch" {
        timer
    } else {
        let step = el("Stepper", json!({ "key": "mins", "label": cx.t("Minutes", "Dakika"), "min": 1, "max": 180, "value": mins }));
        col(vec![timer, step])
    };
    // The tile's title is the label: the face does not repeat it.
    Ok(json!({ "title": label, "spec": spec }))
}

/// What a new Expenses tile sorts into (the edit sheet shows them as its category rows).
pub(crate) const EXPENSE_CATEGORIES: &[&str] = &["Food", "Transport", "Home", "Other"];

fn expenses(cx: &Cx) -> Result<Value, String> {
    let cats = cx.words("categories");
    // The user's own categories (the edit sheet's rows); a category goes into the expressions as a
    // quoted word, so it has no quotes of its own. The picker holds five.
    let mut cats: Vec<String> = cats.into_iter().map(|c| c.replace(['\'', '"', '\\', '{', '}'], "").chars().take(14).collect::<String>()).filter(|c| !c.is_empty()).take(5).collect();
    if cats.is_empty() {
        let own: &[&str] = if cx.tr { &["Yemek", "Ulaşım", "Ev", "Diğer"] } else { EXPENSE_CATEGORIES };
        cats = own.iter().map(|c| c.to_string()).collect();
    }
    let d = Data::new(cx, "expenses");
    let rows = d.rows();
    let unit = cx.text("currency");
    // A sum in an expression, with the currency after it when there is one.
    let suffix = unit.as_deref().map_or(String::new(), |u| format!(" + ' {}'", u.replace(['\'', '"', '\\', '{', '}'], "")));
    let form = json!({ "type": "Form", "props": { "key": "entry", "to": d.to(), "submit": cx.t("Add", "Ekle") }, "children": [
        el("Input", json!({ "key": "amount", "placeholder": cx.t("Amount", "Tutar") })),
        el("Segmented", json!({ "key": "category", "options": cats, "value": cats[0] }))
    ] });
    let month_sum = format!("sum(month({rows}), 'amount')");
    let month = |hero: &str| el(hero, json!({ "key": "month", "label": cx.t("This month", "Bu ay"), "unit": if hero == "Metric" { unit.clone() } else { None }, "value": format!("{{{{= {month_sum}}}}}") }));
    let today = el("Metric", json!({ "key": "today", "label": cx.t("Today", "Bugün"), "unit": unit, "value": format!("{{{{= sum(today({rows}), 'amount')}}}}") }));
    let budget = cx.num("budget").filter(|b| *b > 0.0).map(|b| {
        el("Progress", json!({ "key": "budget", "label": format!("{} {}", cx.t("Budget", "Bütçe"), num_text(b)), "style": "bar", "warn": 90,
            "value": format!("{{{{= min(100, round({month_sum} * 100 / {}))}}}}", num_text(b)) }))
    });
    // The month by category: a chip per category, its name and what went to it this month.
    let chips = |n: usize| {
        let kids: Vec<Value> = cats.iter().take(n).enumerate().map(|(i, c)| {
            el("Badge", json!({ "key": format!("cat{i}"), "text": format!("{{{{= '{c} ' + sum(filter(month({rows}), x => x.category == '{c}'), 'amount')}}}}") }))
        }).collect();
        json!({ "type": "Stack", "props": { "direction": "horizontal", "gap": 8 }, "children": kids })
    };
    let spec = if cx.size == "1x1" {
        // One cell holds the month's sum, large: what was spent is entered at a larger size.
        month("Display")
    } else if cx.rows() == 1 {
        // One row: the month beside today (or the budget's use), no form to squeeze in.
        row(vec![(5, month("Metric")), (7, budget.unwrap_or(today))])
    } else if cx.wide() {
        // The entry and the sums on the left; on the right the month by category, one row each, over
        // the latest entries.
        let ledger = d.records(json!({ "fields": ["amount", "category", "ts"], "load": "entry", "delete": true, "limit": 2, "empty": cx.t("No expenses yet", "Henüz harcama yok") }));
        let by_cat: Vec<Value> = cats.iter().map(|c| json!({ "key": c, "value": format!("{{{{= sum(filter(month({rows}), x => x.category == '{c}'), 'amount'){suffix}}}}}") })).collect();
        let cats_kv = el("KeyValue", json!({ "key": "cats", "items": by_cat }));
        let mut left = vec![form, row(vec![(6, month("Metric")), (6, today)])];
        left.extend(budget);
        row(vec![(6, col(left)), (6, col(vec![cats_kv, ledger]))])
    } else {
        // A 2x2: the form, the month beside today (or the budget), the month by category.
        col(vec![form, row(vec![(6, month("Metric")), (6, budget.unwrap_or(today))]), chips(3)])
    };
    let fields = json!([{ "name": "amount", "type": "number", "required": true }, { "name": "category", "type": "text" }]);
    Ok(d.finish(json!({ "title": cx.t("Expenses", "Harcamalar"), "spec": spec }), fields))
}

fn habits(cx: &Cx) -> Result<Value, String> {
    let mut names = cx.words("habits");
    if names.len() < 2 {
        names.push(cx.t("Other", "Diğer").to_string());
    }
    // A name goes into the tile's expressions as a quoted word: no quotes of its own, kept short.
    let names: Vec<String> = names.into_iter().map(|n| n.replace(['\'', '"', '\\', '{', '}', '~'], "").chars().take(18).collect::<String>()).filter(|n| !n.is_empty()).take(4).collect();
    let listed = names.join(", ");
    let d = Data::new(cx, "log");
    let rows = d.rows();
    // A habit's row: its key (an empty box, ticked once it is done today: one press marks it, a second
    // takes today's mark back), its name, and its streak as an icon-and-number chip.
    let done = |n: &str| format!("len(filter(today({rows}), x => x.habit == '{n}')) > 0");
    let press = |n: &str| match &d.collection {
        // A collection's record is written through the collection: a press marks it (the collection
        // tools take one back).
        Some(_) => json!([{ "set": { "mark.habit": n } }, { "submit": "mark", "to": d.to() }]),
        None => json!([
            { "set": { "mark.habit": format!("={} ? '~' : '{n}'", done(n)), "log": format!("=filter(state.log, x => x.habit != '{n}' || len(today([x])) == 0)") } },
            { "submit": "mark", "to": "log" },
            { "set": { "log": "=filter(state.log, x => x.habit != '~')" } }
        ]),
    };
    // A row: the tick key, then the habit's name with its streak in days.
    let habit_row = |i: usize, n: &str| {
        let key = el("Button", json!({ "key": format!("mark{i}"), "label": n, "icon": format!("{{{{= {} ? 'square-check' : 'square'}}}}", done(n)), "do": press(n), "align": "start" }));
        let streak = el("Text", json!({ "key": format!("streak{i}"), "text": format!("{{{{= '{n} · ' + streak(filter({rows}, x => x.habit == '{n}')) + ' {}'}}}}", cx.t("d", "gün")) }));
        row(vec![(2, key), (10, streak)])
    };
    // A one-row tile holds two habits; a 2x2 three under today's tally, or four on their own.
    let shown = if cx.rows() == 1 { 2 } else { 4 };
    let list: Vec<Value> = names.iter().take(shown).enumerate().map(|(i, n)| habit_row(i, n)).collect();
    let quoted: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
    let tally = format!("{{{{= len(filter([{}], h => len(filter(today({rows}), x => x.habit == h)) > 0))}}}}", quoted.join(", "));
    let today = el("Metric", json!({ "key": "today", "label": cx.t("Done today", "Bugün yapılan"), "value": tally, "unit": format!("/ {}", names.len()) }));
    let tight = json!({ "type": "Stack", "props": { "direction": "vertical", "gap": 8 }, "children": list });
    let spec = if cx.rows() == 1 || names.len() > 3 { tight } else { col(vec![today, tight]) };
    let mut out = json!({ "title": cx.t("Habits", "Alışkanlıklar"), "spec": spec, "state": { "mark": {} } });
    // A collection's records go through the collection tools; the tile's own log has actions.
    if d.collection.is_none() {
        out["acts"] = json!({ "mark": { "about": format!("mark a habit done now ({listed})"), "list": "log", "op": "add", "field": "habit" } });
    }
    Ok(d.finish(out, json!([{ "name": "habit", "type": "text", "required": true }])))
}

/// A page of notes (gallery.rs notepad), or with `file` a line at a time appended to that file.
fn notes(cx: &Cx) -> Result<Value, String> {
    if let Some(file) = cx.text("file") {
        return Ok(json!({ "title": cx.t("Notes", "Notlar"), "recipe": "quicknote", "fields": { "file": file, "placeholder": cx.text("placeholder") } }));
    }
    gallery::notepad(cx)
}

fn countdown(cx: &Cx) -> Result<Value, String> {
    let label = cx.text("label");
    Ok(json!({ "title": label.clone().unwrap_or_else(|| cx.t("Countdown", "Geri sayım").into()), "recipe": "countdown",
        "fields": { "to": cx.text("to"), "label": label, "done": cx.text("done"), "from": wait_from(cx) } }))
}

/// When a countdown's wait began: the `from` param, else the moment the tile is set up.
pub(crate) fn wait_from(cx: &Cx) -> String {
    cx.text("from").unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%dT%H:%M").to_string())
}

fn weather(cx: &Cx) -> Result<Value, String> {
    let (lat, lon) = (cx.num("lat").unwrap_or(0.0), cx.num("lon").unwrap_or(0.0));
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err("kit weather: lat -90..90, lon -180..180".into());
    }
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&forecast_hours=12&forecast_days=5&timezone=auto"
    );
    Ok(json!({ "title": cx.text_or("place", "Weather", "Hava"), "recipe": "weather", "source": { "url": url, "every": 900 } }))
}

fn stat(cx: &Cx) -> Result<Value, String> {
    let label = cx.text("label");
    let mut out = json!({ "title": label.clone().unwrap_or_else(|| cx.t("Stat", "Değer").into()), "recipe": "metric",
        "fields": { "value": cx.params.get("value").cloned(), "label": label, "unit": cx.text("unit"), "icon": cx.text("icon") } });
    if let Some(url) = cx.text("url") {
        out["source"] = json!({ "url": url, "every": cx.num("every").map_or(600, |e| e as u64) });
    } else if !cx.params.get("value").is_some_and(|v| v.is_number() || v.as_str().is_some_and(|s| s.contains("{{"))) {
        return Err("kit stat: value is a number, or a JSON path with url".into());
    }
    if let Some(fields) = out["fields"].as_object_mut() {
        fields.retain(|_, v| !v.is_null());
    }
    Ok(out)
}

fn links(cx: &Cx) -> Result<Value, String> {
    let mut keys = Vec::new();
    for l in cx.list("links").into_iter().take(12) {
        let (label, url) = match &l {
            Value::String(u) => (u.trim_start_matches("https://").trim_start_matches("www.").split(['.', '/']).next().unwrap_or("").to_string(), u.clone()),
            Value::Object(o) => (o.get("label").and_then(Value::as_str).unwrap_or("").to_string(), o.get("url").and_then(Value::as_str).unwrap_or("").to_string()),
            _ => continue,
        };
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(format!("kit links: \"{url}\" is not a web address (https://...)"));
        }
        let mut label = if label.is_empty() { url.clone() } else { label };
        if let Some(first) = label.chars().next() {
            label = first.to_uppercase().chain(label.chars().skip(1)).collect();
        }
        keys.push(json!({ "label": key_label(&label), "url": url }));
    }
    if keys.is_empty() {
        return Err("kit links: links, e.g. [{\"label\": \"Mail\", \"url\": \"https://mail.example.com\"}]".into());
    }
    let n = keys.len() as u32;
    let size = match (cx.size.as_str(), n) {
        ("2x2", _) => "2x2",
        (_, n) if n > 6 => "2x2",
        (s, n) if n > 4 || s == "3x1" => "3x1",
        _ => "2x1",
    };
    let columns = if size == "2x2" { n.div_ceil(3).clamp(2, 4).min(n) } else { n };
    Ok(json!({ "title": cx.t("Links", "Bağlantılar"), "size": size, "spec": el("Keypad", json!({ "key": "links", "columns": columns.max(1), "keys": keys })) }))
}

fn kanban(cx: &Cx) -> Result<Value, String> {
    let mut columns = cx.words("columns");
    if columns.len() < 2 {
        columns = if cx.tr { vec!["Yapılacak", "Sürüyor", "Bitti"] } else { vec!["To do", "Doing", "Done"] }.into_iter().map(String::from).collect();
    }
    // A column's name goes into expressions as a quoted word.
    let mut columns: Vec<String> = columns.into_iter().map(|c| c.replace(['\'', '"', '\\', '{', '}'], "").chars().take(16).collect::<String>()).filter(|c| !c.is_empty()).collect();
    columns.truncate(3);
    if columns.len() < 2 {
        return Err("kit kanban: two or more columns".into());
    }
    let d = Data::new(cx, "cards");
    let rows = d.rows();
    let fields = json!([{ "name": "text", "type": "text", "required": true }, { "name": "status", "type": "text" }]);
    let count = |c: &str| format!("{{{{= len(filter({rows}, x => x.status == '{c}'))}}}}");
    if cx.rows() == 1 {
        // The strip: the next two cards of the second column (what is under way), each one key from
        // the next column, beside how many wait in the first.
        let (first, doing) = (&columns[0], &columns[1]);
        let next = d.records(json!({ "fields": ["text"], "where": { "status": doing }, "limit": 2, "move": { "field": "status", "to": columns }, "empty": cx.t("Nothing under way", "Süren iş yok") }));
        let waiting = el("Metric", json!({ "key": "waiting", "label": first, "value": count(first) }));
        return Ok(d.finish(json!({ "title": cx.t("Board", "Pano"), "spec": row(vec![(8, next), (4, waiting)]) }), fields));
    }
    // A new card goes into the first column; its arrow key moves it on, column by column.
    let form = json!({ "type": "Form", "props": { "key": "card", "to": d.to(), "submit": cx.t("Add", "Ekle"), "values": { "status": columns[0] } }, "children": [
        el("Input", json!({ "key": "text", "placeholder": cx.t("New card", "Yeni kart") }))
    ] });
    // A column: its name and count over its cards.
    let column = |c: &str| d.records(json!({ "label": c, "fields": ["text"], "where": { "status": c }, "move": { "field": "status", "to": columns }, "load": "card", "delete": true, "empty": cx.t("Empty", "Boş") }));
    // A board with no cards at all: one empty state for the board in place of its columns.
    let (some, none) = (format!("len({rows}) > 0"), format!("len({rows}) == 0"));
    let shown = |mut e: Value, cond: &str| {
        e["props"]["when"] = json!(cond);
        e
    };
    let blank = shown(d.records(json!({ "fields": ["text"], "limit": 1, "empty": cx.t("No cards yet: add the first one above", "Henüz kart yok: ilkini yukarıdan ekle") })), &none);
    let spec = if cx.wide() {
        // The board: its columns side by side.
        let span = 12 / columns.len() as u32;
        col(vec![form, shown(row(columns.iter().map(|c| (span, column(c))).collect()), &some), blank])
    } else {
        // A square board shows one column at a time; the picker says which, with its count.
        let options: Vec<Value> = columns.iter().map(|c| json!(c)).collect();
        let pick = el("Segmented", json!({ "key": "view", "options": options, "value": columns[0] }));
        let first = &columns[0];
        let cards = d.records(json!({ "fields": ["text"], "where": { "status": format!("{{{{= state.view || '{first}'}}}}") }, "move": { "field": "status", "to": columns }, "load": "card", "delete": true, "empty": cx.t("No cards here", "Burada kart yok") }));
        col(vec![form, shown(pick, &some), shown(cards, &some), blank])
    };
    Ok(d.finish(json!({ "title": cx.t("Board", "Pano"), "spec": spec }), fields))
}

fn reading(cx: &Cx) -> Result<Value, String> {
    let d = Data::new(cx, "books");
    let rows = d.rows();
    let form = json!({ "type": "Form", "props": { "key": "book", "to": d.to(), "submit": cx.t("Add", "Ekle") }, "children": [
        el("Input", json!({ "key": "title", "placeholder": cx.text_or("placeholder", "Title", "Başlık") }))
    ] });
    let books = d.records(json!({ "fields": ["title", "ts"], "check": "read", "load": "book", "delete": true, "reorder": true, "empty": cx.t("Nothing to read yet", "Henüz okunacak yok") }));
    let left = el("Metric", json!({ "key": "left", "label": cx.t("To read", "Okunacak"), "value": format!("{{{{= len({rows}) - sum({rows}, 'read')}}}}") }));
    let spec = if cx.rows() == 1 {
        // The strip: the next two unread, ticked in place, beside how many are left (the larger tile
        // adds them).
        let next = d.records(json!({ "fields": ["title"], "check": "read", "where": { "read": false }, "limit": 2, "empty": cx.t("Nothing to read yet", "Henüz okunacak yok") }));
        row(vec![(8, next), (4, left)])
    } else if cx.wide() { row(vec![(5, col(vec![form, left])), (7, books)]) } else { col(vec![form, books]) };
    let fields = json!([{ "name": "title", "type": "text", "required": true }, { "name": "read", "type": "bool" }]);
    let mut out = json!({ "title": cx.t("Reading", "Okuma listesi"), "spec": spec });
    if d.collection.is_none() {
        out["acts"] = list_acts("books", "title", Some("read"), "book");
    }
    Ok(d.finish(out, fields))
}

fn calculator(cx: &Cx) -> Result<Value, String> {
    Ok(json!({ "title": cx.t("Calculator", "Hesap makinesi"), "recipe": "calculator" }))
}

fn converter(cx: &Cx) -> Result<Value, String> {
    let Some(id) = cx.text("pair") else { return converter_pick(cx) };
    let &(_, from, to, factor, offset) = PAIRS.iter().find(|p| p.0 == id).ok_or_else(|| format!("kit converter: pair is one of {}", PAIR_IDS.join(", ")))?;
    let offset_text = if offset == 0.0 { String::new() } else { format!(" + {}", num_text(offset)) };
    let input = el("Input", json!({ "key": "v", "label": from, "placeholder": "0" }));
    // The label names the unit, so the number carries none (a "mi MI" pair said it twice).
    let out = el("Metric", json!({ "key": "out", "label": to,
        "value": format!("{{{{= round(num(state.v || 0) * {}{offset_text}, 2)}}}}", num_text(factor)) }));
    Ok(json!({ "title": format!("{from} → {to}"), "spec": row(vec![(6, input), (6, out)]), "state": { "v": "1" } }))
}

type Pair = (&'static str, &'static str, &'static str, f64, f64);

/// A pair's reverse (mi-km for km-mi), or the pair itself when the table has none.
fn rev(p: &Pair) -> Pair {
    PAIRS.iter().find(|q| q.1 == p.2 && q.2 == p.1).copied().unwrap_or(*p)
}

/// The pairs the picker offers, one direction each (the reverse is one tap on the swap key away).
const PICK: &[&str] = &["km-mi", "kg-lb", "c-f", "m-ft", "cm-in", "l-gal"];

/// One converter for every pair: the user picks the units on the tile (the option's value is the pair's
/// place in PICK, so each expression indexes one short list); a swap key reverses them.
fn converter_pick(cx: &Cx) -> Result<Value, String> {
    let pairs: Vec<Pair> = PICK.iter().filter_map(|id| PAIRS.iter().find(|p| p.0 == *id).copied()).collect();
    let list = |f: &dyn Fn(&Pair) -> String| format!("[{}]", pairs.iter().map(f).collect::<Vec<_>>().join(", "));
    let at = "[num(state.pair || 0)]";
    let (fw, bw) = (list(&|p| num_text(p.3)), list(&|p| num_text(rev(p).3)));
    let (ofw, obw) = (list(&|p| num_text(p.4)), list(&|p| num_text(rev(p).4)));
    let (ua, ub) = (list(&|p| format!("'{}'", p.1)), list(&|p| format!("'{}'", p.2)));
    // An empty field reads as its placeholder, 0, so the result is always a number.
    let value = format!("{{{{= round(num(state.v || 0) * (state.rev ? {bw} : {fw}){at} + (state.rev ? {obw} : {ofw}){at}, 2)}}}}");
    let from = format!("{{{{= (state.rev ? {ub} : {ua}){at}}}}}");
    let to = format!("{{{{= (state.rev ? {ua} : {ub}){at}}}}}");
    let options: Vec<Value> = pairs.iter().enumerate().map(|(i, p)| json!({ "value": i.to_string(), "label": format!("{} {}", p.1, p.2) })).collect();
    let input = el("Input", json!({ "key": "v", "label": from, "placeholder": "0" }));
    let swap = el("Button", json!({ "icon": "arrow-up-down", "label": cx.t("Swap", "Çevir"), "do": { "set": { "rev": "=!state.rev" } } }));
    let pick = el("Segmented", json!({ "key": "pair", "options": options, "value": "0" }));
    // A new converter shows one of the first pair converted, not a blank.
    let state = json!({ "v": "1" });
    if cx.size == "2x1" {
        // The strip: the number and its conversion; the pair is the one picked on the larger tile
        // (or set in Edit).
        let out = el("Metric", json!({ "key": "out", "label": to.clone(), "value": value.clone() }));
        return Ok(json!({ "title": cx.t("Unit converter", "Birim çevirici"), "size": "2x1", "spec": row(vec![(5, input), (2, swap), (5, out)]), "state": state }));
    }
    let out = el("Display", json!({ "key": "out", "label": to, "value": value }));
    Ok(json!({ "title": cx.t("Unit converter", "Birim çevirici"), "size": "2x2",
        "spec": col(vec![row(vec![(10, input), (2, swap)]), out, pick]), "state": state }))
}

/// A zone name the shell can pass to TZ: letters, digits, _ + - and /.
fn zone_ok(z: &str) -> bool {
    !z.is_empty() && z.len() <= 40 && !z.starts_with(['/', '-', '.']) && !z.contains("..") && z.chars().all(|c| c.is_ascii_alphanumeric() || "_+-/".contains(c))
}

fn worldclock(cx: &Cx) -> Result<Value, String> {
    let zones = cx.words("zones");
    if zones.is_empty() || zones.len() > 4 {
        return Err("kit worldclock: 1 to 4 zones, e.g. [\"Europe/London\", \"America/New_York\"]".into());
    }
    if let Some(bad) = zones.iter().find(|z| !zone_ok(z)) {
        return Err(format!("kit worldclock: \"{bad}\" is not an IANA zone name (Europe/London)"));
    }
    let labels = cx.words("labels");
    let label = |i: usize, z: &str| labels.get(i).cloned().unwrap_or_else(|| z.rsplit('/').next().unwrap_or(z).replace('_', " "));
    let fmt: Vec<String> = (0..zones.len()).map(|i| format!("\\\"t{i}\\\":\\\"%s\\\",\\\"d{i}\\\":\\\"%s\\\"")).collect();
    let vals: Vec<String> = zones.iter().map(|z| format!("\"$(TZ={z} date +%H:%M)\" \"$(TZ={z} date +%a)\"")).collect();
    let command = format!("printf \"{{{}}}\" {}", fmt.join(","), vals.join(" "));
    let n = zones.len() as u32;
    let metric = |i: usize, z: &str| el("Metric", json!({ "key": format!("z{i}"), "label": label(i, z), "value": format!("{{{{t{i}}}}}"), "delta": format!("{{{{d{i}}}}}") }));
    let size = match cx.size.as_str() {
        "2x2" => "2x2",
        // The compact strip shows the first two places.
        "2x1" => "2x1",
        _ if n > 2 => "3x1",
        s => s,
    };
    let spec = if size == "2x1" {
        // Two places, their times alone (the day would not fit under them).
        let bare = |i: usize, z: &str| el("Metric", json!({ "key": format!("z{i}"), "label": label(i, z), "value": format!("{{{{t{i}}}}}") }));
        row(zones.iter().take(2).enumerate().map(|(i, z)| (12 / n.min(2), bare(i, z))).collect())
    } else if size == "2x2" {
        let cells: Vec<(u32, Value)> = zones.iter().enumerate().map(|(i, z)| (if n == 1 { 12 } else { 6 }, metric(i, z))).collect();
        row(cells)
    } else {
        row(zones.iter().enumerate().map(|(i, z)| (12 / n, metric(i, z))).collect())
    };
    Ok(json!({ "title": cx.t("World clock", "Dünya saati"), "size": size, "spec": spec, "source": { "command": command, "every": 30 } }))
}

fn nowplaying(cx: &Cx) -> Result<Value, String> {
    Ok(json!({ "title": cx.t("Now playing", "Çalan"), "recipe": "media", "fields": { "player": cx.text("player") } }))
}

fn sysmon(cx: &Cx) -> Result<Value, String> {
    Ok(json!({ "title": cx.t("System", "Sistem"), "recipe": "system" }))
}

fn feed(cx: &Cx) -> Result<Value, String> {
    let url = cx.text("url").unwrap_or_default();
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("kit feed: url is a JSON address (https://...)".into());
    }
    let items = cx.text("items").unwrap_or_else(|| "items".into());
    Ok(json!({ "title": cx.t("Feed", "Akış"), "recipe": "feed", "fields": { "items": items, "key": cx.text("key") },
        "source": { "url": url, "every": cx.num("every").map_or(900, |e| e as u64) } }))
}

/// The time as the hero. Beside it what comes next: the next two events or reminders in a strip, the
/// month with their days filled in a taller tile (the Today tile's source).
fn clock(cx: &Cx) -> Result<Value, String> {
    let (cols, rows) = dims(&cx.size);
    let time = |label: &str| el("Display", json!({ "key": "time", "label": label, "value": "{{clock|time}}" }));
    let next = el("Agenda", json!({ "key": "next", "items": "{{items|take:2}}", "empty": cx.t("Nothing coming up", "Yaklaşan bir şey yok") }));
    let month = el("Calendar", json!({ "key": "month", "marked": "{{items|pluck:at}}" }));
    let spec = match (rows, cols) {
        (1, 1) => time("{{clock|day}}"),
        (1, _) => row(vec![(6, time("{{clock|day}} {{clock|date}}")), (6, next)]),
        // The time beside the month: a month under the time only gets room for dots, not day numbers.
        (_, 2) => row(vec![(5, time("{{clock|day}} {{clock|date}}")), (7, month)]),
        _ => row(vec![(7, time("{{clock|day}} {{clock|date}}")), (5, month)]),
    };
    Ok(json!({ "title": cx.t("Clock", "Saat"), "spec": spec, "source": gallery::upcoming() }))
}

// ---------------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------------

pub const TOOLS: &[Tool] = &[Tool { name: "tile_kit", describe, schema, run }];

fn describe() -> String {
    let mut text = format!(
        "A designed small app or live tile in one short call, expanded and checked by the OS: {{entry}} or {{kit, \
         params}}, + id?, title?, size?, cell?, place?. entry: a tile_catalog id ({} designed widgets), added as is; \
         params/size/plate given override its own. Data kits (expenses, habits, kanban, reading) take \
         collection:<name> to share records.\nKITS (* required):\n{}",
        crate::catalog::ENTRIES.len(),
        catalog_text()
    );
    if crate::workspaces::composer() {
        text.push_str("\nWORKSPACE: pass place:{workspace} (the workspace you are composing) and id ws-<workspace>-<name>.");
    }
    text
}

fn schema() -> Value {
    object(
        json!({
            "entry": { "type": "string", "description": "a tile_catalog id, instead of kit" },
            "kit": { "type": "string" },
            "params": { "type": "object" },
            "id": { "type": "string" },
            "title": { "type": "string" },
            "size": { "type": "string", "enum": tiles::SIZES },
            "cell": { "type": "array", "items": { "type": "integer" } },
            "plate": { "type": "string" },
            "place": { "type": "object", "description": "{workspace, material, cell: [col, row]}" }
        }),
        &[],
    )
}

/// render_ui arguments for a kit call (tile_kit's, or a render_many tile with `kit`), and the tag the
/// view keeps ({id, params}).
pub fn to_args(call: &Value) -> Result<(Value, Value, Vec<String>), String> {
    // A catalog entry is its kit call: its kit, params (the given ones on top), size and plate. Its words
    // follow the UI language, as its other sizes' views (catalog::entry_call) and its preview do.
    let localized = opt(call, "entry").is_some() && crate::paths::ui_lang() == "tr";
    let (call, mut notes) = match opt(call, "entry") {
        Some(_) => crate::catalog::entry_call(call)?,
        None => (call.clone(), Vec::new()),
    };
    let call = &call;
    if arg(call, "kit").is_empty() {
        return Err("tile_kit: give entry (a tile_catalog id) or kit".into());
    }
    let kit = find(arg(call, "kit"))?;
    if crate::workspaces::composer() && is_command(kit.id) {
        return Err(format!("kit {}: its source is a command, which is not available while composing a workspace", kit.id));
    }
    if arg(call, "kit") != kit.id {
        notes.push(format!("kit {}->{}", arg(call, "kit"), kit.id));
    }
    let e = expand_in(kit, opt(call, "params"), arg(call, "size"), localized)?;
    notes.extend(e.notes);
    let mut args = e.args;
    // A data kit on a collection makes it (additive: an existing collection only gains missing fields),
    // once the tile is valid: the args carry it as `_collection` until `prepare` takes it.
    let id = match arg(call, "id") {
        "" => free_id(kit.id),
        id => id.to_string(),
    };
    // The first state only seeds a new tile: an update keeps what the user set.
    if crate::artifact::read_view(&crate::tiles::normalize_id(&id).0).is_some() {
        if let Some(o) = args.as_object_mut() {
            o.remove("state");
        }
    }
    args["id"] = json!(id);
    if let Some(t) = opt(call, "title") {
        args["title"] = t.clone();
    }
    for (k, v) in opt(call, "place").and_then(Value::as_object).into_iter().flatten() {
        if ["workspace", "material", "salience", "size", "cell"].contains(&k.as_str()) {
            args[k] = v.clone();
        }
    }
    for k in ["workspace", "material", "salience", "actions", "menu", "plate", "cell", "views"] {
        if let Some(v) = opt(call, k) {
            args[k] = v.clone();
        }
    }
    Ok((args, json!({ "id": kit.id, "params": e.params }), notes))
}

/// The kit's own id when it is free, else the first free id-2, id-3, ...
pub(crate) fn free_id(base: &str) -> String {
    if crate::artifact::read_view(base).is_none() {
        return base.to_string();
    }
    (2..100).map(|n| format!("{base}-{n}")).find(|id| crate::artifact::read_view(id).is_none()).unwrap_or_else(|| base.to_string())
}

/// Prepares a kit call as a tile; the collection a data kit makes is checked against, not written.
pub fn prepare(call: &Value) -> Result<tiles::Prepared, String> {
    let (args, tag, notes) = to_args(call)?;
    prepare_args(args, tag, notes)
}

fn prepare_args(mut args: Value, tag: Value, notes: Vec<String>) -> Result<tiles::Prepared, String> {
    let collection = args.as_object_mut().and_then(|o| o.remove("_collection"));
    let mut p = crate::collections::with_planned(collection.as_ref(), || tiles::prepare(&args))?;
    p.collection = collection;
    p.mark_kit(tag, notes);
    Ok(p)
}

fn run(call: &Value) -> Outcome {
    let (args, tag, notes) = to_args(call)?;
    let draft = Draft::begin(&args, &crate::tiles::normalize_id(arg(&args, "id")).0);
    let placed = prepare_args(args, tag, notes).and_then(tiles::place_with_map);
    if let Some(d) = draft {
        d.end(&placed);
    }
    let text = placed?;
    crate::turnlog::rendered();
    ok(text)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::spec::Report;

    /// Params that make every kit draw (the smallest a model would send).
    pub(crate) fn sample(id: &str) -> Value {
        match id {
            "checklist" => json!({ "items": ["Milk", "Bread", "Eggs"] }),
            "habits" => json!({ "habits": ["Run", "Read", "Stretch"] }),
            "countdown" => json!({ "to": "2027-06-01", "label": "Trip" }),
            "weather" => json!({ "lat": 41.01, "lon": 28.97, "place": "Istanbul" }),
            "stat" => json!({ "value": "stargazers_count", "label": "Stars", "url": "https://api.github.com/repos/rust-lang/rust" }),
            "links" => json!({ "links": [{ "label": "Mail", "url": "https://mail.example.com" }, "https://github.com", { "label": "Calendar", "url": "https://cal.example.com" }] }),
            "worldclock" => json!({ "zones": ["Europe/London", "America/New_York", "Asia/Tokyo"] }),
            "feed" => json!({ "url": "https://hn.algolia.com/api/v1/search?tags=front_page", "items": "hits", "key": "title" }),
            "expenses" => json!({ "currency": "TRY", "budget": 5000 }),
            "counter" => json!({ "label": "Water", "goal": 8 }),
            "timer" => json!({ "mode": "countdown", "minutes": 10 }),
            "converter" => json!({ "pair": "c-f" }),
            _ => json!({}),
        }
    }

    /// Every kit, at its own size and at every size it lists, expands to a spec that passes the checks
    /// (spec validation, the decoration and fill rules, expressions and ops) with no source probing.
    #[test]
    fn every_kit_expands_to_a_valid_tile() {
        for kit in KITS {
            let mut sizes: Vec<&str> = vec![""];
            sizes.extend(kit.sizes.iter().copied());
            for size in sizes {
                let e = expand(kit, Some(&sample(kit.id)), size).unwrap_or_else(|e| panic!("{} {size}: {e}", kit.id));
                let args = e.args;
                let (spec, size) = match args["recipe"].as_str() {
                    Some(r) => {
                        let r = crate::recipes::find(r).unwrap();
                        let has_source = args.get("source").is_some() || r.default_source(&args).is_some();
                        let x = crate::recipes::expand(r, &args, has_source, None).unwrap_or_else(|e| panic!("{}: {e}", kit.id));
                        (x.spec, x.size)
                    }
                    None => (args["spec"].clone(), args["size"].as_str().unwrap_or("2x1").to_string()),
                };
                let r = Report::check(&spec, "spec");
                assert!(r.errors.is_empty(), "{} {size}: {:?}\n{spec}", kit.id, r.errors);
                let v = crate::taste::judge(&spec, "spec", &size, true);
                assert!(v.errors.is_empty(), "{} {size}: {:?}", kit.id, v.errors);
                let mut fixes = crate::autofix::Fixes::default();
                let mut again = spec.clone();
                crate::autofix::tree(&mut again, "spec", &mut fixes);
                assert!(fixes.line().is_none(), "{} {size}: a kit needs no autofix: {:?}", kit.id, fixes.line());
                let lints = crate::spec::lint_tile(&r, &crate::spec::TileContext { title: kit.id, size: &size, material: None, source_every: None, data_file: false });
                assert!(!lints.iter().any(|l| l.starts_with("UNSOURCED") || l.starts_with("DENSITY") || l.starts_with("RECORDS")), "{} {size}: {lints:?}", kit.id);
            }
        }
    }

    /// The kits that declare actions for tile_act declare valid ones, and each runs on the kit's own
    /// starting state.
    #[test]
    fn kit_actions_are_valid_and_run() {
        let want = [
            ("checklist", "toggle(item), untick_all"),
            ("tasks", "add(text), clear_done, remove(item), toggle(item)"),
            ("counter", "dec, inc, reset"),
            ("habits", "mark(habit)"),
            ("notes", "add(text), set(text), tick(item)"),
            ("reading", "add(title), clear_done, remove(item), toggle(item)"),
            ("tally", "dec, inc, reset"),
            ("since", "done_now"),
            ("tick", "add(text), clear_done, remove(item), toggle(item)"),
            ("life", "clear, run, seed, step"),
        ];
        let mut with = Vec::new();
        for kit in all() {
            let Ok(e) = expand(kit, Some(&sample(kit.id)), "") else { continue };
            let Some(acts) = e.args.get("acts") else { continue };
            let keys: Vec<String> = crate::spec::program::parse(&e.args).map(|p| p.keys.into_iter().map(|(k, _)| k).collect()).unwrap_or_default();
            let checked = crate::tileact::check(acts, &keys).unwrap_or_else(|err| panic!("{}: {err}", kit.id));
            with.push((kit.id, crate::tileact::summary(&checked)));
            // Each action without arguments runs on the starting state; a list's add takes a line.
            let mut view = e.args.clone();
            view["acts"] = checked.clone();
            let state = e.args.get("state").cloned().unwrap_or(json!({}));
            for (name, a) in checked.as_object().unwrap() {
                let args: serde_json::Map<String, Value> = a["args"].as_object().unwrap().iter().map(|(k, _)| (k.clone(), json!("Milk"))).collect();
                if args.contains_key("item") {
                    continue;
                }
                let r = crate::tileact::apply(&view, &state, name, Some(&Value::Object(args)), 1000.0);
                assert!(r.is_ok(), "{} {name}: {r:?}", kit.id);
            }
        }
        let got: Vec<(&str, &str)> = with.iter().map(|(k, s)| (*k, s.as_str())).collect();
        for w in want {
            assert!(got.contains(&w), "{w:?} in {got:?}");
        }
    }

    #[test]
    fn a_checklist_is_sized_by_its_items() {
        let kit = find("checklist").unwrap();
        for n in 1..=12 {
            let items: Vec<String> = (0..n).map(|i| format!("Item {i}")).collect();
            let e = expand(kit, Some(&json!({ "items": items })), "").unwrap();
            let size = e.args["size"].as_str().unwrap().to_string();
            assert!(Report::check(&e.args["spec"], "spec").errors.is_empty(), "{n}");
            let v = crate::taste::judge(&e.args["spec"], "spec", &size, true);
            assert!(v.errors.is_empty() && !v.lints.iter().any(|l| l.starts_with("FILL") || l.starts_with("TRUNC")), "{n} {size}: {:?}", v.lints);
        }
    }

    #[test]
    fn the_command_kits_are_the_ones_with_a_command_source() {
        for kit in KITS {
            let e = expand(kit, Some(&sample(kit.id)), "").unwrap();
            let source = e.args.get("source").cloned().or_else(|| {
                let r = crate::recipes::find(e.args["recipe"].as_str()?).ok()?;
                r.default_source(&e.args)
            });
            let command = source.is_some_and(|s| s.get("command").is_some());
            assert_eq!(command, COMMAND_KITS.contains(&kit.id), "{}", kit.id);
        }
    }

    #[test]
    fn kit_calls_are_short() {
        for kit in KITS {
            let call = json!({ "kit": kit.id, "params": sample(kit.id) });
            let tokens = call.to_string().len() / 4;
            assert!(tokens <= 60, "{}: {tokens} tokens", kit.id);
        }
        assert!(catalog_text().lines().count() == KITS.len() + 1, "one line per kit and one for the catalog's widgets");
    }

    #[test]
    fn params_are_coerced_or_refused() {
        let kit = find("counter").unwrap();
        let mut notes = Vec::new();
        let p = check_params(kit, Some(&json!({ "lable": "Cups", "goal": "8" })), &mut notes).unwrap();
        assert_eq!((p["label"].as_str(), p["goal"].as_f64()), (Some("Cups"), Some(8.0)));
        assert_eq!(notes, vec!["param lable->label"]);
        assert!(check_params(kit, Some(&json!({ "colour": 1 })), &mut notes).unwrap_err().contains("no param"));
        let habits = find("habits").unwrap();
        assert!(check_params(habits, None, &mut notes).unwrap_err().contains("needs habits"));
        let p = check_params(habits, Some(&json!({ "habits": "Run, Read" })), &mut notes).unwrap();
        assert_eq!(p["habits"], json!(["Run", "Read"]));
        assert_eq!(find("habit").unwrap().id, "habits", "a near kit name is taken");
        assert!(find("spaceship").is_err());
    }

    /// Every element of a spec, depth first.
    fn walk(v: &Value, out: &mut Vec<Value>) {
        out.push(v.clone());
        for c in v["children"].as_array().into_iter().flatten() {
            walk(c, out);
        }
    }

    fn by_key(spec: &Value, key: &str) -> Value {
        let mut all = Vec::new();
        walk(spec, &mut all);
        all.into_iter().find(|e| e["props"]["key"] == key).unwrap_or_else(|| panic!("no {key} in {spec}"))
    }

    /// A `{{= expr}}` prop of an element evaluated on a state at a moment.
    fn shown(el: &Value, prop: &str, state: &Value, now: f64, today: f64) -> Value {
        let src = el["props"][prop].as_str().unwrap().trim_start_matches("{{=").trim_end_matches("}}").trim().to_string();
        crate::spec::expr::eval_str(&src, &crate::spec::expr::Env::new(state, &Value::Null, now, today)).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    /// A board is its columns: each a Records of the cards with its status, moving on to the next
    /// column; a new card goes into the first. The strip shows what is under way.
    #[test]
    fn a_board_lays_out_its_columns_and_adds_to_the_first() {
        let kit = find("kanban").unwrap();
        let p = json!({ "columns": ["Next", "Doing", "Done", "Later"] });
        let wide = expand(kit, Some(&p), "3x2").unwrap();
        let mut all = Vec::new();
        walk(&wide.args["spec"], &mut all);
        let cols: Vec<&Value> = all.iter().filter(|e| e["type"] == "Records" && e["props"]["where"].is_object()).collect();
        assert_eq!(cols.len(), 3, "three columns at most");
        // An empty board shows one empty state for the board, the columns only once a card is there.
        let blank = all.iter().find(|e| e["type"] == "Records" && e["props"]["where"].is_null()).unwrap();
        assert_eq!(blank["props"]["when"], json!("len(state.cards) == 0"));
        assert!(all.iter().any(|e| e["type"] == "Grid" && e["props"]["when"] == json!("len(state.cards) > 0")));
        assert_eq!(cols[1]["props"]["where"], json!({ "status": "Doing" }));
        assert_eq!(cols[1]["props"]["label"], json!("Doing"));
        assert_eq!(cols[0]["props"]["move"]["to"], json!(["Next", "Doing", "Done"]));
        let form = all.iter().find(|e| e["type"] == "Form").unwrap();
        assert_eq!(form["props"]["values"], json!({ "status": "Next" }));
        let strip = expand(kit, Some(&p), "2x1").unwrap();
        let peek = by_key(&strip.args["spec"], "cards");
        assert_eq!((peek["props"]["where"].clone(), peek["props"]["limit"].clone()), (json!({ "status": "Doing" }), json!(2)));
        assert!(expand(kit, Some(&json!({ "columns": ["'", "Solo"] })), "3x2").is_err(), "one column is no board");
    }

    /// A shopping list is the tile's own: the items seed it, unticked, in the order given; the strip
    /// ticks the next open ones and the square one clears what is ticked.
    #[test]
    fn a_tick_list_seeds_its_items_and_clears_the_ticked() {
        use crate::spec::ops;
        let kit = find("tick").unwrap();
        let e = expand(kit, Some(&json!({ "items": ["Milk", "Bread"] })), "2x2").unwrap();
        let mut state = e.args["state"].clone();
        let items = state["items"].as_array().unwrap().clone();
        assert_eq!(items.iter().map(|i| (i["text"].clone(), i["done"].clone())).collect::<Vec<_>>(), vec![(json!("Bread"), json!(false)), (json!("Milk"), json!(false))]);
        state["items"][1]["done"] = json!(true);
        let clear = by_key(&e.args["spec"], "clear");
        let ops = ops::parse(&clear["props"]["do"]).unwrap();
        ops::apply(&mut state, &ops, &Value::Null, ops::Clock { now: 0.0, today: 0.0 }).unwrap();
        assert_eq!(state["items"].as_array().unwrap().len(), 1);
        assert_eq!(state["items"][0]["text"], json!("Bread"));
    }

    /// The user's categories are the picker's options and the chips of the month; they go into the
    /// expressions cleaned, five at most, and without any the kit's own four are the rows to edit.
    #[test]
    fn expenses_sort_into_the_users_own_categories() {
        let kit = find("expenses").unwrap();
        let e = expand(kit, Some(&json!({ "categories": ["Rent", "Cat's food", "Books", "Bus", "Gifts", "Extra"], "currency": "EUR" })), "2x2").unwrap();
        let spec = &e.args["spec"];
        let picker = by_key(spec, "category");
        assert_eq!(picker["props"]["options"], json!(["Rent", "Cats food", "Books", "Bus", "Gifts"]));
        assert_eq!(picker["props"]["value"], "Rent");
        let (t0, day) = (1_800_000_000.0, 86_400.0);
        let state = json!({ "expenses": [
            { "amount": 700, "category": "Rent", "ts": t0 - 2.0 * day },
            { "amount": 12.5, "category": "Cats food", "ts": t0 - 60.0 },
            { "amount": 30, "category": "Rent", "ts": t0 - 40.0 * day },
        ] });
        assert_eq!(shown(&by_key(spec, "cat0"), "text", &state, t0, t0 - 3600.0), json!("Rent 700"), "this month only");
        assert_eq!(shown(&by_key(spec, "cat1"), "text", &state, t0, t0 - 3600.0), json!("Cats food 12.5"));
        assert_eq!(shown(&by_key(spec, "month"), "value", &state, t0, t0 - 3600.0), json!(712.5));
        assert_eq!(shown(&by_key(spec, "today"), "value", &state, t0, t0 - 3600.0), json!(12.5));
        let mut all = Vec::new();
        walk(spec, &mut all);
        assert!(all.iter().any(|x| x["props"]["key"] == "month" && x["props"]["unit"] == "EUR"));
        // No categories: the kit's own, and the edit sheet shows them as its rows.
        let e = expand(kit, Some(&json!({})), "2x2").unwrap();
        assert_eq!(by_key(&e.args["spec"], "category")["props"]["options"], json!(EXPENSE_CATEGORIES));
        let view = json!({ "kit": { "id": "expenses", "params": {} } });
        let form = crate::tileform::form_of("x", &view, &json!({}));
        let rows = form["fields"].as_array().unwrap().iter().find(|f| f["name"] == "categories").unwrap();
        assert_eq!((rows["kind"].as_str(), &rows["value"]), (Some("list"), &json!(EXPENSE_CATEGORIES)));
    }

    /// A habit's key marks it done today with one press and takes today's mark back with the next;
    /// its chip counts the days in a row, and the tally the habits done today.
    #[test]
    fn a_habit_is_marked_with_one_press_and_keeps_its_streak() {
        use crate::spec::ops;
        let kit = find("habits").unwrap();
        let e = expand(kit, Some(&json!({ "habits": ["Run", "Read"] })), "2x2").unwrap();
        let spec = &e.args["spec"];
        let (day, t0) = (86_400.0, 1_800_000_000.0);
        let today = t0 - 3600.0;
        let mut state = e.args["state"].clone();
        state["log"] = json!([{ "habit": "Run", "ts": today - day + 10.0 }, { "habit": "Run", "ts": today - 2.0 * day + 10.0 }]);
        let press = ops::parse(&by_key(spec, "mark0")["props"]["do"]).unwrap();
        let clock = ops::Clock { now: t0, today };
        assert_eq!(shown(&by_key(spec, "mark0"), "icon", &state, t0, today), json!("square"));
        assert_eq!(shown(&by_key(spec, "streak0"), "text", &state, t0, today), json!("Run · 2 d"), "yesterday's run stands");
        ops::apply(&mut state, &press, &Value::Null, clock).unwrap();
        assert_eq!(state["log"].as_array().unwrap().len(), 3);
        assert_eq!(shown(&by_key(spec, "mark0"), "icon", &state, t0, today), json!("square-check"));
        assert_eq!(shown(&by_key(spec, "streak0"), "text", &state, t0, today), json!("Run · 3 d"));
        assert_eq!(shown(&by_key(spec, "today"), "value", &state, t0, today), json!(1));
        // The second press takes today's mark back; the days before stay.
        ops::apply(&mut state, &press, &Value::Null, clock).unwrap();
        assert_eq!(state["log"].as_array().unwrap().len(), 2, "{}", state["log"]);
        assert!(state["log"].as_array().unwrap().iter().all(|r| r["habit"] == "Run"));
        assert_eq!(shown(&by_key(spec, "today"), "value", &state, t0, today), json!(0));
        // Another habit's press leaves Run alone.
        let other = ops::parse(&by_key(spec, "mark1")["props"]["do"]).unwrap();
        ops::apply(&mut state, &other, &Value::Null, clock).unwrap();
        assert_eq!(shown(&by_key(spec, "streak1"), "text", &state, t0, today), json!("Read · 1 d"));
        assert_eq!(shown(&by_key(spec, "streak0"), "text", &state, t0, today), json!("Run · 2 d"));
    }

    #[test]
    fn worldclock_zones_are_checked() {
        let k = find("worldclock").unwrap();
        assert!(expand(k, Some(&json!({ "zones": ["Europe/London; rm -rf ~"] })), "").is_err());
        let e = expand(k, Some(&json!({ "zones": ["Europe/London"] })), "").unwrap();
        let cmd = e.args["source"]["command"].as_str().unwrap();
        assert!(cmd.contains("TZ=Europe/London date +%H:%M"), "{cmd}");
    }
}

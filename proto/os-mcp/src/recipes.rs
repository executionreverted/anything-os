//! Recipes: designed tiles the agent fills with data instead of writing a spec. render_ui takes
//! `recipe` + `fields` (+ `source`): each field is a path into the source's JSON ("current.temperature_2m"),
//! a `{{binding}}`, or with no source the value itself. The recipe picks the layout for the tile size,
//! so every size fills its box with one hero, structured details and a visual when the data has one.
//! Words the OS writes (labels) follow the UI language.
use crate::probe;
use crate::taste::dims;
use serde_json::{json, Map, Value};

/// What a field holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// A number.
    Num,
    /// An array of numbers.
    Series,
    /// An array of strings (times, names).
    Labels,
    /// An array of rows (strings or objects).
    Items,
    /// Words a person reads: literal unless a `{{binding}}` or a path the data has.
    Words,
    /// An ISO date or time.
    When,
}

struct Field {
    name: &'static str,
    kind: Kind,
    required: bool,
}

const fn f(name: &'static str, kind: Kind) -> Field {
    Field { name, kind, required: false }
}

const fn req(name: &'static str, kind: Kind) -> Field {
    Field { name, kind, required: true }
}

pub struct Recipe {
    pub name: &'static str,
    /// One line for the tool description.
    about: &'static str,
    fields: &'static [Field],
    /// The sizes it is designed for; others map to the nearest one.
    sizes: &'static [&'static str],
    default_size: &'static str,
    /// Paths tried for fields the agent leaves out, kept when the source's data has them.
    defaults: &'static [(&'static str, &'static str)],
    /// The source used when the agent gives none.
    source: Option<fn(&Value) -> Value>,
    build: fn(&Cx) -> Value,
}

pub const RECIPES: &[Recipe] = &[
    Recipe {
        name: "weather",
        about: "current weather, details, the next hours and (3x2) the next four days. Open-Meteo needs no fields: url https://api.open-meteo.com/v1/forecast?latitude=..&longitude=..&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&forecast_hours=12&forecast_days=5&timezone=auto",
        fields: &[
            req("temp", Kind::Num),
            f("code", Kind::Num),
            f("day", Kind::Num),
            f("condition", Kind::Words),
            f("feels", Kind::Num),
            f("humidity", Kind::Num),
            f("wind", Kind::Num),
            f("high", Kind::Num),
            f("low", Kind::Num),
            f("rain", Kind::Num),
            f("hourly", Kind::Series),
            f("hours", Kind::Labels),
            f("days", Kind::Labels),
            f("days_code", Kind::Series),
            f("days_high", Kind::Series),
            f("days_low", Kind::Series),
        ],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "3x2",
        defaults: &[
            ("temp", "current.temperature_2m"),
            ("code", "current.weather_code"),
            ("day", "current.is_day"),
            ("feels", "current.apparent_temperature"),
            ("humidity", "current.relative_humidity_2m"),
            ("wind", "current.wind_speed_10m"),
            ("high", "daily.temperature_2m_max[0]"),
            ("low", "daily.temperature_2m_min[0]"),
            ("rain", "daily.precipitation_probability_max[0]"),
            ("hourly", "hourly.temperature_2m"),
            ("hours", "hourly.time"),
            ("days", "daily.time"),
            ("days_code", "daily.weather_code"),
            ("days_high", "daily.temperature_2m_max"),
            ("days_low", "daily.temperature_2m_min"),
        ],
        source: None,
        build: weather,
    },
    Recipe {
        name: "clock",
        about: "the local time, day and month (no source)",
        fields: &[],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: clock,
    },
    Recipe {
        name: "calendar",
        about: "this month (or `month`), marked days, optional agenda items [{at, end, text}]",
        fields: &[f("marked", Kind::Items), f("month", Kind::When), f("items", Kind::Items)],
        sizes: &["1x1", "2x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: calendar,
    },
    Recipe {
        name: "agenda",
        about: "the day's events: items [{at, end, text}] (ISO or HH:MM)",
        fields: &[req("items", Kind::Items)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: agenda,
    },
    Recipe {
        name: "media",
        about: "now playing with controls; source and fields are automatic, `player` (e.g. spotify) follows one player",
        fields: &[f("player", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "3x2",
        defaults: &[],
        source: Some(media_source),
        build: media,
    },
    Recipe {
        name: "system",
        about: "cpu, memory, disk in % (+ temp, history); with no source the OS reads them every 5 s",
        fields: &[f("cpu", Kind::Num), f("memory", Kind::Num), f("disk", Kind::Num), f("temp", Kind::Num), f("history", Kind::Series)],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "3x1",
        defaults: &[("cpu", "cpu"), ("memory", "memory"), ("disk", "disk"), ("history", "history")],
        source: Some(system_source),
        build: system,
    },
    Recipe {
        name: "ticker",
        about: "a stock or coin: price, previous or change (%), series, symbol, currency",
        fields: &[
            req("price", Kind::Num),
            f("previous", Kind::Num),
            f("change", Kind::Num),
            f("series", Kind::Series),
            f("symbol", Kind::Words),
            f("currency", Kind::Words),
        ],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: ticker,
    },
    Recipe {
        name: "feed",
        about: "headlines or any list: items (strings, or objects with `key` naming the text field); a one-row tile rotates them",
        fields: &[req("items", Kind::Items), f("key", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: feed,
    },
    Recipe {
        name: "todo",
        about: "a checklist the user ticks: items (strings or {text, done})",
        fields: &[req("items", Kind::Items)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: todo,
    },
    Recipe {
        name: "countdown",
        about: "time left until `to` (ISO), with `label`, `done` (what it says after) and `from` (when the wait began: a strip shows the share gone)",
        fields: &[req("to", Kind::When), f("label", Kind::Words), f("done", Kind::Words), f("from", Kind::When)],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: countdown,
    },
    Recipe {
        name: "quote",
        about: "a quotation: text, by",
        fields: &[req("text", Kind::Words), f("by", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: quote,
    },
    Recipe {
        name: "note",
        about: "a short note: text",
        fields: &[req("text", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: note,
    },
    Recipe {
        name: "contact",
        about: "a person: name, role, photo, email, phone, place",
        fields: &[
            req("name", Kind::Words),
            f("role", Kind::Words),
            f("photo", Kind::Words),
            f("email", Kind::Words),
            f("phone", Kind::Words),
            f("place", Kind::Words),
        ],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: contact,
    },
    Recipe {
        name: "metric",
        about: "any number with its trend: value, label, unit, icon, previous, series, labels, target",
        fields: &[
            req("value", Kind::Num),
            f("label", Kind::Words),
            f("unit", Kind::Words),
            f("icon", Kind::Words),
            f("previous", Kind::Num),
            f("series", Kind::Series),
            f("labels", Kind::Labels),
            f("target", Kind::Num),
        ],
        sizes: &["1x1", "2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: metric,
    },
    Recipe {
        name: "calculator",
        about: "a working calculator: keys, the running expression and the result (no fields)",
        fields: &[],
        sizes: &["2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: calculator,
    },
    Recipe {
        name: "quicknote",
        about: "a field that appends each note as a line to `file` (default ~/Notes/inbox.md) and shows its latest lines",
        fields: &[f("file", Kind::Words), f("placeholder", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x2",
        defaults: &[],
        source: Some(quicknote_source),
        build: quicknote,
    },
    Recipe {
        name: "tasks",
        about: "a to-do list the user adds to: a field, saved tasks with ticks, edit (press a row) and delete",
        fields: &[f("placeholder", Kind::Words)],
        sizes: &["2x2", "3x2", "2x1"],
        default_size: "2x2",
        defaults: &[],
        source: None,
        build: tasks,
    },
    Recipe {
        name: "pomodoro",
        about: "a focus timer: `minutes` (default 25), `label`; notifies when done and counts today's sessions",
        fields: &[f("minutes", Kind::Num), f("label", Kind::Words)],
        sizes: &["2x1", "3x1", "2x2", "3x2"],
        default_size: "2x1",
        defaults: &[],
        source: None,
        build: pomodoro,
    },
];

pub fn find(name: &str) -> Result<&'static Recipe, String> {
    RECIPES.iter().find(|r| r.name == name).ok_or_else(|| {
        format!("unknown recipe \"{name}\" ({})", RECIPES.iter().map(|r| r.name).collect::<Vec<_>>().join(", "))
    })
}

/// The named recipes as lines for the render_ui description (the ones no kit covers): name{fields,
/// * = required}: what it shows.
pub fn catalog_text_of(names: &[&str]) -> String {
    RECIPES
        .iter()
        .filter(|r| names.contains(&r.name))
        .map(|r| {
            let fields: Vec<String> = r.fields.iter().map(|f| format!("{}{}", f.name, if f.required { "*" } else { "" })).collect();
            format!("- {}{{{}}}: {}", r.name, fields.join(", "), r.about)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Recipe {
    /// The recipe takes no fields (the clock): every tile of it shows the same thing.
    pub fn fieldless(&self) -> bool {
        self.fields.is_empty()
    }

    /// The recipe has a design of its own for `size` ("2x2").
    pub fn designed_for(&self, size: &str) -> bool {
        self.sizes.contains(&size)
    }

    /// The source the recipe brings when the agent gives none.
    pub fn default_source(&self, args: &Value) -> Option<Value> {
        self.source.map(|s| s(args.get("fields").unwrap_or(&Value::Null)))
    }
}

/// A recipe made concrete for one tile.
pub struct Expansion {
    pub spec: Value,
    pub size: String,
    /// What was applied, for the agent.
    pub notes: Vec<String>,
}

/// One field's value.
#[derive(Clone, Debug)]
enum Val {
    /// A path into the source's JSON.
    Path(String),
    /// A string with `{{bindings}}` the agent wrote.
    Bound(String),
    Lit(Value),
}

/// What a builder reads.
pub struct Cx {
    cols: u32,
    rows: u32,
    tr: bool,
    parsed: Vec<(String, Val)>,
}

impl Cx {
    fn get(&self, name: &str) -> Option<&Val> {
        self.parsed.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn t(&self, en: &'static str, tr: &'static str) -> &'static str {
        if self.tr {
            tr
        } else {
            en
        }
    }

    /// The field through `filters` ("round", "take:12|time"), then `suffix`: a binding or a literal.
    fn v(&self, name: &str, filters: &str, suffix: &str) -> Value {
        let pipe = |e: &str| if filters.is_empty() { e.to_string() } else { format!("{e}|{filters}") };
        match self.get(name) {
            None => Value::Null,
            Some(Val::Path(p)) => Value::String(format!("{{{{{}}}}}{suffix}", pipe(p))),
            Some(Val::Bound(s)) => {
                let t = s.trim();
                if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
                    Value::String(format!("{{{{{}}}}}{suffix}", pipe(&t[2..t.len() - 2])))
                } else {
                    Value::String(format!("{s}{suffix}"))
                }
            }
            Some(Val::Lit(v)) => lit(v, filters, suffix),
        }
    }

    /// A number with a unit: "7°", "75%" (Turkish writes the sign first: "%75"), "21 km/h".
    fn pct(&self, name: &str) -> Value {
        if self.tr {
            match self.v(name, "round", "") {
                Value::String(s) => Value::String(format!("%{s}")),
                other => other,
            }
        } else {
            self.v(name, "round", "%")
        }
    }

    fn text(&self, name: &str) -> Value {
        self.v(name, "", "")
    }

    /// A literal string field (not bound), for values the recipe computes with (`key`, `player`).
    fn word(&self, name: &str) -> String {
        match self.get(name) {
            Some(Val::Lit(Value::String(s))) => s.clone(),
            _ => String::new(),
        }
    }

    /// Up to `n` rows of an array field.
    fn take(&self, name: &str, n: usize) -> Value {
        match self.get(name) {
            Some(Val::Lit(Value::Array(a))) => Value::Array(a.iter().take(n).cloned().collect()),
            _ => self.v(name, &format!("take:{n}"), ""),
        }
    }

    /// Row `i` of an array field through `filters`, then `suffix`: `{{daily.time[1]|day}}`.
    fn at(&self, name: &str, i: usize, filters: &str, suffix: &str) -> Value {
        let pipe = |e: String| if filters.is_empty() { e } else { format!("{e}|{filters}") };
        match self.get(name) {
            Some(Val::Path(p)) => Value::String(format!("{{{{{}}}}}{suffix}", pipe(format!("{p}[{i}]")))),
            Some(Val::Lit(Value::Array(a))) => a.get(i).map_or(Value::Null, |v| lit(v, filters, suffix)),
            _ => Value::Null,
        }
    }

    /// A literal number field.
    fn num(&self, name: &str) -> Option<f64> {
        match self.get(name) {
            Some(Val::Lit(v)) => v.as_f64(),
            _ => None,
        }
    }

    fn wide(&self) -> bool {
        self.cols >= 3
    }
}

/// A literal value through the filters the recipe asks for (only `round` changes a literal).
fn lit(v: &Value, filters: &str, suffix: &str) -> Value {
    let round = filters.split('|').any(|f| f == "round");
    match v {
        Value::Number(n) if round => Value::String(format!("{}{suffix}", n.as_f64().unwrap_or(0.0).round() as i64)),
        Value::Number(n) => Value::String(format!("{n}{suffix}")),
        Value::String(s) => Value::String(format!("{s}{suffix}")),
        other if suffix.is_empty() => other.clone(),
        other => Value::String(format!("{other}{suffix}")),
    }
}

/// A path as the binder reads it: names, dots and [index].
fn path_like(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '['])
        && s.chars().all(|c| c.is_alphanumeric() || "._-[]".contains(c))
        && s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
}

/// Expands `recipe` for a tile. `has_source`: the tile has a live source; `data`: what it returned
/// when render_ui probed it.
pub fn expand(r: &Recipe, args: &Value, has_source: bool, data: Option<&Value>) -> Result<Expansion, String> {
    let given = match args.get("fields") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err("fields: an object mapping recipe fields to source paths or values".into()),
    };
    let names: Vec<&str> = r.fields.iter().map(|f| f.name).collect();
    if let Some(bad) = given.keys().find(|k| !names.contains(&k.as_str())) {
        return Err(format!("recipe {}: no field \"{bad}\" (fields: {})", r.name, names.join(", ")));
    }
    let mut notes = Vec::new();
    let mut found = Vec::new();
    let mut parsed = Vec::new();
    let mut missing = Vec::new();
    for field in r.fields {
        let from_default = !given.contains_key(field.name);
        let v = given.get(field.name).cloned().or_else(|| {
            let path = r.defaults.iter().find(|(n, _)| *n == field.name)?.1;
            (has_source && data.is_none_or(|d| probe::get_path(d, path).is_some())).then(|| Value::String(path.into()))
        });
        let resolves = |p: &str| data.is_some_and(|d| probe::get_path(d, p).is_some());
        let val = match v {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.contains("{{") => Some(Val::Bound(s)),
            Some(Value::String(s)) if field.kind == Kind::Words => {
                Some(if has_source && path_like(&s) && resolves(&s) { Val::Path(s) } else { Val::Lit(Value::String(s)) })
            }
            Some(Value::String(s)) if field.kind == Kind::When && !(has_source && path_like(&s)) => Some(Val::Lit(Value::String(s))),
            Some(Value::String(_)) if !has_source && matches!(field.kind, Kind::Series | Kind::Labels | Kind::Items) => {
                return Err(format!("recipe {}: field {} needs an array, or a source and a path into it", r.name, field.name));
            }
            Some(Value::String(s)) if has_source => {
                if !path_like(&s) {
                    return Err(format!("recipe {}: field {} is \"{s}\", which is not a path into the source's data (e.g. current.temp)", r.name, field.name));
                }
                match data {
                    Some(d) if probe::get_path(d, &s).is_none() => {
                        let shape = probe::shape(d);
                        if field.required {
                            return Err(format!("recipe {}: field {} names {s}, which the source's data lacks ({shape})", r.name, field.name));
                        }
                        notes.push(format!("field {} left out: the data has no {s}", field.name));
                        None
                    }
                    _ => Some(Val::Path(s)),
                }
            }
            Some(Value::String(s)) if matches!(field.kind, Kind::Num) => match s.trim().parse::<f64>() {
                Ok(n) => Some(Val::Lit(json!(n))),
                Err(_) => return Err(format!("recipe {}: field {} needs a number, or a source and a path", r.name, field.name)),
            },
            Some(v) => Some(Val::Lit(v)),
        };
        match val {
            Some(v) => {
                if from_default {
                    if let Val::Path(p) = &v {
                        found.push(format!("{} = {p}", field.name));
                    }
                }
                parsed.push((field.name.to_string(), v));
            }
            None if field.required => missing.push(field.name),
            None => {}
        }
    }
    if !found.is_empty() {
        notes.insert(0, format!("fields from the data: {}", found.join(", ")));
    }
    if !missing.is_empty() {
        return Err(format!(
            "recipe {} needs {} ({}). Fields are paths into the source's JSON, or values when there is no source.",
            r.name,
            missing.join(", "),
            if has_source { "the source is set" } else { "there is no source" }
        ));
    }
    let asked = args.get("size").and_then(Value::as_str).unwrap_or("");
    let size = pick_size(r, asked);
    if !asked.is_empty() && asked != size {
        notes.push(format!("size {asked} -> {size} (designed for {})", r.sizes.join(", ")));
    }
    let (cols, rows) = dims(&size);
    // A tile's words are English in either UI language; the agent writes its own when it translates one.
    let cx = Cx { cols, rows, tr: false, parsed };
    Ok(Expansion { spec: (r.build)(&cx), size, notes })
}

/// The size a recipe draws: the asked one when it is designed for it (wider rows and 4x2 reuse the
/// widest design), else the nearest designed size with the same number of rows.
fn pick_size(r: &Recipe, asked: &str) -> String {
    if !crate::tiles::SIZES.contains(&asked) {
        return r.default_size.to_string();
    }
    if r.sizes.contains(&asked) {
        return asked.to_string();
    }
    let (c, rows) = dims(asked);
    let wide = |s: &&str| dims(s).1 == rows && dims(s).0 >= 3;
    if c >= 3 && r.sizes.iter().any(wide) {
        return asked.to_string();
    }
    let same_rows = r.sizes.iter().filter(|s| dims(s).1 == rows).min_by_key(|s| dims(s).0.abs_diff(c));
    same_rows.or_else(|| r.sizes.iter().min_by_key(|s| dims(s).0.abs_diff(c) + dims(s).1.abs_diff(rows) * 2)).unwrap_or(&r.default_size).to_string()
}

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// Space between the parts of a tile; the same everywhere so edges and rhythm line up.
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

/// A 12-column row; each child is (span, element).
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

/// KeyValue rows for the (label, value) pairs whose value is there; None when none is.
fn rows(pairs: Vec<(&str, Value)>, key: &str) -> Option<Value> {
    let items: Vec<Value> = pairs.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| json!({ "key": k, "value": v })).collect();
    (!items.is_empty()).then(|| el("KeyValue", json!({ "key": key, "items": items })))
}

fn one_or_col(mut kids: Vec<Value>) -> Value {
    if kids.len() == 1 {
        kids.remove(0)
    } else {
        col(kids)
    }
}

// ---------------------------------------------------------------------------------------------
// Recipes
// ---------------------------------------------------------------------------------------------

fn weather(cx: &Cx) -> Value {
    let condition = if cx.has("condition") {
        cx.text("condition")
    } else if cx.has("code") {
        cx.v("code", "weather", "")
    } else {
        Value::Null
    };
    let icon = if cx.has("code") { cx.v("code", "weather_icon", "") } else { Value::Null };
    let temp = cx.v("temp", "round", "°");
    let hero = el("Metric", json!({ "key": "temp", "label": condition, "icon": icon, "value": temp }));
    let wind_unit = cx.t(" km/h", " km/sa");
    let now = rows(
        vec![
            (cx.t("Feels like", "Hissedilen"), cx.v("feels", "round", "°")),
            (cx.t("Humidity", "Nem"), cx.pct("humidity")),
            (cx.t("Wind", "Rüzgâr"), cx.v("wind", "round", wind_unit)),
        ],
        "now",
    );
    let day = rows(
        vec![
            (cx.t("High", "En yüksek"), cx.v("high", "round", "°")),
            (cx.t("Low", "En düşük"), cx.v("low", "round", "°")),
            (cx.t("Rain", "Yağış"), cx.pct("rain")),
        ],
        "day",
    );
    let hours = cx.has("hourly").then(|| {
        let labels = if cx.has("hours") { cx.v("hours", "take:12|time", "") } else { Value::Null };
        el("Chart", json!({ "key": "hours", "kind": "area", "data": cx.v("hourly", "take:12", ""), "labels": labels,
            "label": cx.t("Next 12 h", "12 saat"), "unit": "°" }))
    });
    let spark = cx.has("hourly").then(|| el("Chart", json!({ "key": "hours", "kind": "area", "data": cx.v("hourly", "take:12", "") })));
    // With a code the sky is the OS's own dot glyph (sun, cloud, rain, snow, storm, fog, the moon by
    // night) beside the temperature, in place of the line icon.
    if cx.has("code") {
        let is_day = if cx.has("day") { cx.v("day", "", "") } else { Value::Null };
        let glyph = el("Glyph", json!({ "key": "sky", "weather": cx.v("code", "", ""), "day": is_day, "scale": 6 }));
        let hero = el("Metric", json!({ "key": "temp", "label": condition, "value": temp }));
        let line = cx.has("hourly").then(|| el("Sparkline", json!({ "key": "hours", "kind": "line", "data": cx.v("hourly", "take:12", "") })));
        // The next four days (the first row of the daily lists is today): the day, its sky as a line
        // icon, the high, the low under it.
        let forecast = ["days", "days_code", "days_high", "days_low"].iter().all(|f| cx.has(f)).then(|| {
            row((1..=4)
                .map(|i| {
                    (3, el("Metric", json!({ "key": format!("day{i}"), "label": cx.at("days", i, "day", ""), "icon": cx.at("days_code", i, "weather_icon", ""),
                        "value": cx.at("days_high", i, "round", "°"), "delta": cx.at("days_low", i, "round", "°") })))
                })
                .collect())
        });
        return match (cx.rows, cx.cols) {
            (1, 1) => row(vec![(5, glyph), (7, el("Metric", json!({ "key": "temp", "value": cx.v("temp", "round", "°") })))]),
            (1, c) => {
                let mut parts = vec![(if c >= 3 { 2 } else { 3 }, glyph), (if c >= 3 { 3 } else { 4 }, hero)];
                match (line, now) {
                    (Some(s), Some(n)) if c >= 3 => parts.extend([(3, n), (4, s)]),
                    (Some(s), _) => parts.push((5, s)),
                    (None, Some(n)) => parts.push((if c >= 3 { 3 } else { 5 }, n)),
                    (None, None) => {}
                }
                row(parts)
            }
            (_, c) => {
                let top = if c >= 3 {
                    let mut parts = vec![(2, glyph), (3, hero)];
                    parts.extend(now.map(|n| (3, n)));
                    parts.extend(day.clone().map(|d| (4, d)));
                    row(parts)
                } else {
                    let mut parts = vec![(3, glyph), (4, hero)];
                    parts.extend(now.clone().map(|n| (5, n)));
                    row(parts)
                };
                match (hours, forecast) {
                    // Wide: the days ahead under today (the square keeps the next hours).
                    (_, Some(f)) if c >= 3 => col(vec![top, f]),
                    (Some(h), _) => col(vec![top, h]),
                    (None, _) if c >= 3 => top,
                    (None, _) => one_or_col([Some(top), day].into_iter().flatten().collect()),
                }
            }
        };
    }
    match (cx.rows, cx.cols) {
        (1, 1) => el("Display", json!({ "key": "temp", "label": condition, "value": cx.v("temp", "round", "°") })),
        (1, c) => {
            let mut parts = vec![(if c >= 3 { 3 } else { 5 }, hero)];
            match (spark, now) {
                (Some(s), Some(n)) if c >= 3 => parts.extend([(4, n), (5, s)]),
                (Some(s), _) => parts.push((7, s)),
                (None, Some(n)) => parts.push((if c >= 3 { 4 } else { 7 }, n)),
                (None, None) => {}
            }
            if c >= 3 && parts.len() == 2 {
                parts.extend(day.map(|d| (5, d)));
            }
            row(parts)
        }
        (_, c) => {
            let top = if c >= 3 {
                let mut parts = vec![(4, hero)];
                parts.extend(now.map(|n| (4, n)));
                parts.extend(day.clone().map(|d| (4, d)));
                row(parts)
            } else {
                let mut parts = vec![(7, hero)];
                parts.extend(now.clone().map(|n| (5, n)));
                row(parts)
            };
            match hours {
                Some(h) => col(vec![top, h]),
                None if c >= 3 => top,
                None => one_or_col([Some(top), day].into_iter().flatten().collect()),
            }
        }
    }
}

fn clock(cx: &Cx) -> Value {
    let time = || el("Display", json!({ "key": "time", "label": "{{clock|day}} {{clock|date}}", "value": "{{clock|time}}" }));
    match (cx.rows, cx.cols) {
        (1, 1) => el("Display", json!({ "key": "time", "label": "{{clock|day}}", "value": "{{clock|time}}" })),
        (1, _) => time(),
        // The time beside the month: a month under the time only gets room for dots, not day numbers.
        (_, 2) => row(vec![(5, time()), (7, el("Calendar", json!({ "key": "month" })))]),
        _ => row(vec![(7, time()), (5, el("Calendar", json!({ "key": "month" })))]),
    }
}

fn calendar(cx: &Cx) -> Value {
    let month = el("Calendar", json!({ "key": "month", "month": cx.text("month"), "marked": cx.text("marked") }));
    match (cx.rows, cx.cols) {
        (1, _) => el("Display", json!({ "key": "day", "label": "{{clock|day}}", "value": "{{clock|date}}" })),
        (_, 2) => month,
        _ if cx.has("items") => row(vec![(6, month), (6, el("Agenda", json!({ "key": "events", "items": cx.take("items", 6) })))]),
        _ => row(vec![(5, el("Display", json!({ "key": "day", "label": "{{clock|day}}", "value": "{{clock|date}}" }))), (7, month)]),
    }
}

fn agenda(cx: &Cx) -> Value {
    let events = |n| el("Agenda", json!({ "key": "events", "items": cx.take("items", n) }));
    match (cx.rows, cx.cols) {
        (1, _) => events(2),
        (_, 2) => events(6),
        _ => row(vec![(5, el("Calendar", json!({ "key": "month" }))), (7, events(6))]),
    }
}

/// The media source: what an MPRIS player plays, refreshed every second while the tile is visible.
fn media_source(fields: &Value) -> Value {
    match fields.get("player").and_then(Value::as_str).filter(|p| !p.contains("{{")) {
        Some(p) => json!({ "media": true, "player": p }),
        None => json!({ "media": true }),
    }
}

fn media(cx: &Cx) -> Value {
    let player = cx.word("player");
    // No player: the empty state, its line the title ("Nothing playing"), at every size.
    let now = |cover: Value| {
        el(
            "NowPlaying",
            json!({ "key": "now", "title": "{{title}}", "artist": "{{artist}}", "art": "{{art}}", "progress": "{{progress}}",
                "time": "{{time}}", "playing": "{{playing}}", "player": player.clone(), "marquee": true,
                "idle": "{{= data.status == 'none'}}", "cover": cover }),
        )
    };
    let when = |mut e: Value, cond: &str| {
        e["props"]["when"] = json!(cond);
        e
    };
    // A player that gives no cover: a quiet line in its place, not a blank slab.
    let art = el("Image", json!({ "key": "art", "src": "{{art}}", "tone": "color", "fit": "cover", "empty": cx.t("No cover", "Kapak yok") }));
    let run = |cmd: &str| {
        let mut argv = vec![json!("playerctl")];
        if !player.is_empty() {
            argv.extend([json!("-p"), json!(player)]);
        }
        argv.push(json!(cmd));
        Value::Array(argv)
    };
    // Icon first: the words are the keys' tooltips.
    let keys = el(
        "Actions",
        json!({ "key": "keys", "items": [
            { "label": cx.t("Previous", "Önceki"), "icon": "skip-back", "run": run("previous") },
            { "label": "{{toggle}}", "icon": "{{= data.playing ? 'pause' : 'play'}}", "run": run("play-pause") },
            { "label": cx.t("Next", "Sonraki"), "icon": "skip-forward", "run": run("next") }] }),
    );
    // Title, artist, the position (a live stream has no length: no position line, the title stays), keys.
    let info = json!({ "type": "Stack", "props": { "direction": "vertical", "gap": 12 }, "children": [
        el("Heading", json!({ "key": "title", "text": "{{title}}", "level": 2 })),
        el("Text", json!({ "key": "artist", "text": "{{artist}}", "tone": "muted" })),
        when(el("Progress", json!({ "key": "pos", "value": "{{progress}}", "style": "bar" })), "data.timed"),
        when(el("Text", json!({ "key": "time", "text": "{{time}}", "tone": "muted", "size": "sm" })), "data.timed"),
        keys] });
    match (cx.rows, cx.cols) {
        (1, _) => now(json!(true)),
        // The cover large above the track, which leaves its own small one out; with no cover the track
        // takes the tile (its title large, the keys at the foot).
        (_, 2) => col(vec![when(art, "data.art != ''"), now(json!(false))]),
        _ => col(vec![when(now(json!(true)), "data.status == 'none'"), when(row(vec![(5, art), (7, info)]), "data.status != 'none'")]),
    }
}

/// cpu, memory and disk use in % as JSON, from top, free and df, plus the last 60 cpu readings (kept in
/// the runtime directory) as `history` for the chart.
pub(crate) const SYSTEM_COMMAND: &str = "c=$(top -bn1 | awk '/^%Cpu/{print 100-$8; exit}'); h=${XDG_RUNTIME_DIR:-/tmp}/os-cpu-history; \
echo \"$c\" >> \"$h\"; tail -n 60 \"$h\" > \"$h.new\" && mv \"$h.new\" \"$h\"; \
printf '{\"cpu\":%s,\"memory\":%s,\"disk\":%s,\"history\":[%s]}' \"$c\" \"$(free | awk '/^Mem:/{printf \"%.0f\", $3/$2*100}')\" \
\"$(df -P / | awk 'NR==2{print $5+0}')\" \"$(paste -sd, \"$h\")\"";

fn system_source(_: &Value) -> Value {
    json!({ "command": SYSTEM_COMMAND, "every": 5 })
}

fn system(cx: &Cx) -> Value {
    let parts: Vec<(&str, &str, &str)> = [("cpu", "CPU", "cpu"), ("memory", cx.t("Memory", "Bellek"), "memory-stick"), ("disk", "Disk", "hard-drive")]
        .into_iter()
        .filter(|(f, _, _)| cx.has(f))
        .collect();
    let metric = |(f, label, icon): (&str, &str, &str)| el("Metric", json!({ "key": f, "label": label, "icon": icon, "value": cx.v(f, "round", ""), "unit": "%" }));
    let ring = |(f, label, _): (&str, &str, &str)| el("Ring", json!({ "key": f, "label": label, "value": cx.v(f, "round", ""), "max": 100, "unit": "%", "warn": 90 }));
    let temp = cx.has("temp").then(|| el("Metric", json!({ "key": "temp", "label": cx.t("Temp", "Sıcaklık"), "icon": "thermometer", "value": cx.v("temp", "round", "°") })));
    let n = parts.len().max(1) as u32;
    match (cx.rows, cx.cols) {
        (1, 1) => parts.first().map(|p| metric(*p)).or(temp).unwrap_or_else(|| el("Text", json!({ "text": "…" }))),
        (1, c) => {
            let mut all: Vec<Value> = parts.into_iter().map(metric).collect();
            if c >= 3 || all.len() < 3 {
                all.extend(temp);
            }
            let span = 12 / all.len().max(1) as u32;
            row(all.into_iter().map(|m| (span, m)).collect())
        }
        // Rings need room beside them for their reading: only the wide tile has it.
        (_, c) => {
            let rings = row(parts.into_iter().map(|p| (12 / n, if c >= 3 { ring(p) } else { metric(p) })).collect());
            let history = cx.has("history").then(|| el("Chart", json!({ "key": "history", "kind": "area", "data": cx.v("history", "", ""), "label": "CPU", "unit": "%", "min": 0, "max": 100 })));
            match (history, temp) {
                (Some(h), _) => col(vec![rings, h]),
                (None, Some(t)) => col(vec![rings, t]),
                (None, None) => rings,
            }
        }
    }
}

fn ticker(cx: &Cx) -> Value {
    let unit = cx.text("currency");
    let label = cx.text("symbol");
    let hero = if cx.has("previous") {
        el("Delta", json!({ "key": "price", "label": label, "value": cx.v("price", "", ""), "previous": cx.v("previous", "", ""), "unit": unit }))
    } else {
        let delta = if cx.has("change") { cx.v("change", "fixed:2|sign", "%") } else { Value::Null };
        el("Metric", json!({ "key": "price", "label": label, "value": cx.v("price", "", ""), "unit": unit, "delta": delta, "icon": "trending-up" }))
    };
    let chart = |labels: bool| {
        cx.has("series").then(|| {
            let mut p = json!({ "key": "series", "kind": "area", "data": cx.v("series", "", "") });
            if labels {
                p["label"] = json!(cx.t("Trend", "Seyir"));
            }
            el("Chart", p)
        })
    };
    let range = rows(
        vec![
            (cx.t("High", "En yüksek"), if cx.has("series") { cx.v("series", "max", "") } else { Value::Null }),
            (cx.t("Low", "En düşük"), if cx.has("series") { cx.v("series", "min", "") } else { Value::Null }),
            (cx.t("Previous", "Önceki"), cx.v("previous", "", "")),
        ],
        "range",
    );
    match (cx.rows, cx.cols, chart(false)) {
        (1, 1, _) => hero,
        (1, c, Some(ch)) => row(vec![(if c >= 3 { 4 } else { 5 }, hero), (if c >= 3 { 8 } else { 7 }, ch)]),
        (1, _, None) => hero,
        (_, 2, Some(_)) => col(vec![hero, chart(true).unwrap_or_default()]),
        (_, _, Some(_)) => {
            let mut top = vec![(6, hero)];
            top.extend(range.map(|r| (6, r)));
            col(vec![row(top), chart(true).unwrap_or_default()])
        }
        (_, _, None) => {
            let mut top = vec![(7, big(&hero))];
            top.extend(range.map(|r| (5, r)));
            row(top)
        }
    }
}

/// A Metric or Delta as the Display that fills a tall box (its unit joins the value when short).
fn big(hero: &Value) -> Value {
    let p = &hero["props"];
    let unit = p["unit"].as_str().unwrap_or("");
    let value = match (p["value"].as_str(), unit.chars().count()) {
        (Some(v), 1..=2) => format!("{v}{unit}"),
        (Some(v), _) => v.to_string(),
        (None, _) => p["value"].to_string(),
    };
    el("Display", json!({ "key": p["key"], "label": p["label"], "value": value }))
}

/// A one-row feed shows one headline at a time (rotating through eight); taller ones list seven.
fn feed(cx: &Cx) -> Value {
    let key = cx.word("key");
    let one_row = cx.rows == 1;
    let n = if one_row { 8 } else { 7 };
    let items = match (cx.get("items"), key.is_empty()) {
        (Some(Val::Lit(Value::Array(a))), _) => Value::Array(
            a.iter().take(n).map(|it| if key.is_empty() { it.clone() } else { it.get(key.as_str()).cloned().unwrap_or(Value::Null) }).collect(),
        ),
        (_, true) => cx.take("items", n),
        (_, false) => cx.v("items", &format!("take:{n}|pluck:{key}"), ""),
    };
    let mut list = json!({ "key": "items", "items": items });
    if one_row {
        list["rotate"] = json!(6);
    }
    el("List", list)
}

/// The calculator: keys that build the expression, a screen, and the history of what was worked out
/// (`state.hist`, "12×7 = 84"). `=` runs the calculator engine (calc(), os-calc), so a result can be
/// a unit; a wide tile adds a field for typed questions ("5 km to mi") and shows more history.
fn calculator(cx: &Cx) -> Value {
    let put = |label: &str, text: &str| json!({ "label": label, "do": { "set": { "expr": format!("=state.expr + '{text}'") } } });
    // An operator continues from the last result when nothing is typed.
    let op = |label: &str, text: &str| json!({ "label": label, "do": { "set": { "expr": format!("=(state.expr || str(state.res)) + '{text}'") } } });
    let mut keys = vec![
        json!({ "label": "C", "do": [{ "clear": "expr" }, { "clear": "res" }, { "clear": "last" }] }),
        json!({ "label": "←", "do": { "set": { "expr": "=slice(state.expr, 0, -1)" } } }),
        op("%", "%"),
        op("÷", "/"),
    ];
    for (row, sign) in [(["7", "8", "9"], ("×", "×")), (["4", "5", "6"], ("−", "-")), (["1", "2", "3"], ("+", "+"))] {
        keys.extend(row.iter().map(|d| put(d, d)));
        keys.push(op(sign.0, sign.1));
    }
    let mut zero = put("0", "0");
    zero["span"] = json!(2);
    keys.extend([
        zero,
        put(".", "."),
        json!({ "label": "=", "do": solve("state.expr || state.last || '0'", "expr") }),
    ]);
    let screen = el("Metric", json!({
        "key": "screen",
        "label": "{{= state.last ? state.last + ' =' : ''}}",
        "value": "{{= state.expr || str(state.res) || '0'}}"
    }));
    let keypad = el("Keypad", json!({ "key": "keys", "columns": 4, "keys": keys }));
    if !cx.wide() {
        return json!({ "type": "Stack", "props": { "gap": 12 }, "children": [screen, keypad] });
    }
    let field = el("Input", json!({ "key": "typed", "placeholder": cx.t("5 km to mi", "5 km to mi"), "do": solve("state.typed", "typed") }));
    let history = el("List", json!({ "key": "history", "icon": "clock", "items": "{{state.hist|tail:6}}" }));
    row(vec![(7, json!({ "type": "Stack", "props": { "gap": 12 }, "children": [screen, keypad] })), (5, col(vec![field, history]))])
}

/// Works out `source` with the calculator engine: the result on the screen, the line in the history,
/// and `input` (the keys' expression or the field) cleared.
fn solve(source: &str, input: &str) -> Value {
    json!([
        { "append": "hist", "value": format!("=({source}) + ' = ' + calc({source})") },
        { "set": { "res": format!("=calc({source})"), "last": format!("={source}") } },
        { "clear": input }
    ])
}

const NOTES_FILE: &str = "~/Notes/inbox.md";

fn quicknote_source(fields: &Value) -> Value {
    json!({ "file": fields.get("file").and_then(Value::as_str).unwrap_or(NOTES_FILE), "every": 30 })
}

/// A field whose Enter appends a line to the file, over the file's latest lines (read back through the
/// tile's file source, so edits made elsewhere show too).
fn quicknote(cx: &Cx) -> Value {
    let file = match cx.word("file") {
        f if f.is_empty() => NOTES_FILE.to_string(),
        f => f,
    };
    let placeholder = match cx.word("placeholder") {
        p if p.is_empty() => cx.t("Add a note", "Not ekle").to_string(),
        p => p,
    };
    let field = el("Input", json!({
        "key": "line",
        "placeholder": placeholder,
        "do": [{ "write": file, "line": "='- ' + state.line" }, { "clear": "line" }]
    }));
    if cx.rows == 1 {
        // The strip: the field, and the last line written under it.
        return row(vec![(7, field), (5, el("Text", json!({ "key": "latest", "text": "{{tail|last}}", "tone": "muted" })))]);
    }
    let latest = el("List", json!({ "key": "latest", "icon": "file-text", "items": "{{tail|tail:6}}" }));
    col(vec![field, latest])
}

/// Tasks the user adds: a form of one field, and the saved tasks with ticks, newest first.
fn tasks(cx: &Cx) -> Value {
    if cx.rows == 1 {
        // The strip: the next two open tasks, ticked in place, beside how many are open (the larger
        // tile adds them).
        let left = el("Metric", json!({ "key": "left", "label": cx.t("Open", "Açık"), "value": "{{= len(state.tasks) - sum(state.tasks, 'done')}}" }));
        let next = el("Records", json!({ "key": "tasks", "fields": ["text"], "check": "done", "where": { "done": false }, "limit": 2, "empty": cx.t("Nothing to do", "Yapılacak yok") }));
        return row(vec![(8, next), (4, left)]);
    }
    let placeholder = match cx.word("placeholder") {
        p if p.is_empty() => cx.t("New task", "Yeni görev").to_string(),
        p => p,
    };
    let form = json!({ "type": "Form", "props": { "key": "new", "to": "tasks", "submit": cx.t("Add", "Ekle") }, "children": [
        el("Input", json!({ "key": "text", "placeholder": placeholder }))
    ] });
    let list = el("Records", json!({ "key": "tasks", "fields": ["text"], "check": "done", "load": "new", "delete": true, "reorder": true, "empty": cx.t("Nothing to do", "Yapılacak yok") }));
    let left = el("Metric", json!({ "key": "left", "label": cx.t("Open", "Açık"), "value": "{{= len(state.tasks) - sum(state.tasks, 'done')}}" }));
    if cx.wide() {
        row(vec![(5, col(vec![form, left])), (7, list)])
    } else {
        col(vec![form, list])
    }
}

/// A countdown of `minutes` that notifies when it ends and logs the session; taller tiles count today's.
fn pomodoro(cx: &Cx) -> Value {
    let minutes = cx.num("minutes").filter(|m| *m > 0.0 && *m <= 600.0).unwrap_or(25.0);
    // The tile's header already says "Focus": the face shows a label only when one was asked for.
    let asked = cx.word("label");
    let label = if asked.is_empty() { cx.t("Focus", "Odak").to_string() } else { asked.clone() };
    let done = cx.t("Break", "Mola");
    let mut timer = el("Timer", json!({
        "key": "pomo",
        "seconds": (minutes * 60.0).round() as i64,
        "done": done,
        "on_done": [{ "notify": format!("{label}: {}", cx.t("time for a break", "mola zamanı")) }, { "append": "sessions", "value": "=now" }]
    }));
    if !asked.is_empty() {
        timer["props"]["label"] = json!(asked);
    }
    if cx.rows == 1 {
        return timer;
    }
    let today = el("Metric", json!({ "key": "today", "label": cx.t("Sessions today", "Bugün"), "value": "{{= len(today(state.sessions))}}" }));
    let mins = el("Metric", json!({ "key": "minutes", "label": cx.t("Minutes", "Dakika"), "value": format!("{{{{= len(today(state.sessions)) * {minutes}}}}}") }));
    col(vec![timer, row(vec![(6, today), (6, mins)])])
}

fn todo(cx: &Cx) -> Value {
    let n = if cx.rows == 1 { 2 } else { 8 };
    el("Checklist", json!({ "key": "todo", "items": cx.take("items", n) }))
}

fn countdown(cx: &Cx) -> Value {
    // On one row the tile's title names the moment; the face is the time left alone.
    let label = if cx.rows == 1 { Value::Null } else { cx.text("label") };
    // A strip sets the moment, the sentence and the wait gone (`from`) beside the time left.
    let left = el("Countdown", json!({ "key": "left", "to": cx.text("to"), "label": label, "done": cx.text("done"), "from": cx.text("from") }));
    let month = el("Calendar", json!({ "key": "month", "month": cx.text("to"), "marked": [cx.text("to")] }));
    match (cx.rows, cx.cols) {
        (1, _) => left,
        (_, 2) => col(vec![left, month]),
        _ => row(vec![(6, left), (6, month)]),
    }
}

fn quote(cx: &Cx) -> Value {
    let q = el("Quote", json!({ "key": "quote", "text": cx.text("text"), "by": cx.text("by") }));
    framed(cx, q, "rings")
}

fn note(cx: &Cx) -> Value {
    let t = el("Text", json!({ "key": "note", "text": cx.text("text"), "size": "lg" }));
    framed(cx, t, "hatch")
}

/// Words with a quiet generative mark: beside them in a one-row tile, above them like a printed plate
/// in a tall one, so short words never leave the tile half empty.
fn framed(cx: &Cx, words: Value, kind: &str) -> Value {
    let mark = el("Pattern", json!({ "key": "mark", "kind": kind, "seed": 7, "density": 0.45, "focus": [0.8, 0.5], "reach": 0.7 }));
    if cx.rows == 1 {
        row(vec![(9, words), (3, mark)])
    } else {
        col(vec![mark, words])
    }
}

fn contact(cx: &Cx) -> Value {
    let who = el("Avatar", json!({ "key": "who", "name": cx.text("name"), "sub": cx.text("role"), "src": cx.text("photo") }));
    let reach = rows(vec![("E-mail", cx.text("email")), (cx.t("Phone", "Telefon"), cx.text("phone")), (cx.t("Place", "Yer"), cx.text("place"))], "reach");
    let name = cx.word("name");
    let write = el(
        "Actions",
        json!({ "key": "act", "items": [{ "label": cx.t("Write", "Yaz"), "icon": "mail",
            "prompt": (if cx.tr { format!("{name} için bir mesaj taslağı yaz") } else { format!("Draft a message to {name}") }) }] }),
    );
    // A printed portrait when there is a photo, else a quiet halftone: the card's visual.
    let side = if cx.has("photo") {
        el("Image", json!({ "key": "photo", "src": cx.text("photo"), "fit": "cover" }))
    } else {
        el("Pattern", json!({ "key": "mark", "kind": "halftone", "seed": 3, "density": 0.5, "focus": [0.5, 0.4], "reach": 0.8 }))
    };
    match (cx.rows, cx.wide()) {
        (1, _) => row([Some((6, who)), reach.map(|r| (6, r))].into_iter().flatten().collect()),
        (_, false) => col([Some(side), Some(who), reach, Some(write)].into_iter().flatten().collect()),
        (_, true) => row(vec![(7, col([Some(who), reach, Some(write)].into_iter().flatten().collect())), (5, side)]),
    }
}

fn metric(cx: &Cx) -> Value {
    let hero = if cx.has("previous") {
        el("Delta", json!({ "key": "value", "label": cx.text("label"), "value": cx.v("value", "", ""), "previous": cx.v("previous", "", ""), "unit": cx.text("unit") }))
    } else {
        el("Metric", json!({ "key": "value", "label": cx.text("label"), "icon": cx.text("icon"), "value": cx.v("value", "", ""), "unit": cx.text("unit") }))
    };
    let chart = |labels: bool| {
        cx.has("series").then(|| {
            let l = if labels && cx.has("labels") { cx.v("labels", "", "") } else { Value::Null };
            el("Chart", json!({ "key": "series", "kind": "area", "data": cx.v("series", "", ""), "labels": l }))
        })
    };
    let ring = cx.has("target").then(|| el("Ring", json!({ "key": "target", "value": cx.v("value", "", ""), "max": cx.v("target", "", ""), "unit": cx.text("unit") })));
    let range = rows(
        vec![
            (cx.t("High", "En yüksek"), if cx.has("series") { cx.v("series", "max", "") } else { Value::Null }),
            (cx.t("Low", "En düşük"), if cx.has("series") { cx.v("series", "min", "") } else { Value::Null }),
            (cx.t("Target", "Hedef"), cx.v("target", "", "")),
        ],
        "range",
    );
    match (cx.rows, cx.cols) {
        (1, 1) => hero,
        (1, c) => match (chart(false), ring) {
            (Some(ch), _) => row(vec![(if c >= 3 { 4 } else { 5 }, hero), (if c >= 3 { 8 } else { 7 }, ch)]),
            (None, Some(r)) => row(vec![(6, hero), (6, r)]),
            (None, None) => hero,
        },
        (_, c) => match (chart(true), ring) {
            (Some(ch), _) if c >= 3 => {
                let mut top = vec![(6, hero)];
                top.extend(range.map(|r| (6, r)));
                col(vec![row(top), ch])
            }
            (Some(ch), _) => col(vec![hero, ch]),
            (None, Some(r)) => row(vec![(7, big(&hero)), (5, r)]),
            (None, None) => big(&hero),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Report;
    use crate::taste;

    /// Sample data per recipe, as a source would return it (and the fields mapping into it).
    fn sample(name: &str) -> (Value, Option<Value>) {
        match name {
            "weather" => (
                json!({}),
                Some(json!({
                    "current": { "temperature_2m": 7.4, "apparent_temperature": 2.8, "relative_humidity_2m": 75, "wind_speed_10m": 20.9, "weather_code": 3 },
                    "hourly": {
                        "time": (16..28).map(|h| format!("2026-12-{:02}T{:02}:00", 3 + h / 24, h % 24)).collect::<Vec<_>>(),
                        "temperature_2m": [7.5, 7.3, 7.1, 7.0, 6.8, 6.6, 6.5, 6.4, 6.6, 6.9, 7.2, 7.4]
                    },
                    "daily": { "temperature_2m_max": [7.5], "temperature_2m_min": [6.4], "precipitation_probability_max": [98] }
                })),
            ),
            "clock" => (json!({}), None),
            "calendar" => (json!({ "marked": ["2026-12-05", 12] }), None),
            "agenda" => (
                json!({ "items": [
                    { "at": "09:30", "end": "10:00", "text": "Standup" }, { "at": "11:00", "text": "1:1 with Ada" },
                    { "at": "12:30", "text": "Lunch" }, { "at": "14:00", "text": "Design review" },
                    { "at": "16:00", "text": "Ship notes" }, { "at": "18:00", "text": "Gym" }] }),
                None,
            ),
            "media" => (
                json!({ "player": "spotify" }),
                Some(json!({ "status": "playing", "timed": true, "title": "Test tone", "artist": "Signal generator", "art": "assets/ramp.png", "progress": 42,
                    "time": "1:24 / 3:20", "playing": true, "toggle": "Pause" })),
            ),
            "system" => (
                json!({}),
                Some(json!({ "cpu": 12.5, "memory": 41, "disk": 30, "history": [8, 12, 31, 22, 14, 9, 11, 40, 63, 35, 18, 12, 10, 14, 12.5] })),
            ),
            "ticker" => (
                json!({ "price": "bitcoin.usd", "change": "bitcoin.usd_24h_change", "series": "prices", "symbol": "BTC", "currency": "$" }),
                Some(json!({ "bitcoin": { "usd": 97000.5, "usd_24h_change": 1.25 }, "prices": [95000, 96000, 95500, 97000] })),
            ),
            "feed" => (
                json!({ "items": "hits", "key": "title" }),
                Some(json!({ "hits": [
                    { "title": "Rust 2026 released" }, { "title": "A quieter GPU" }, { "title": "Mesa adds a new driver" },
                    { "title": "Wayland turns 18" }, { "title": "Fonts that read at 9 px" }, { "title": "Arch drops a package" },
                    { "title": "The case for dot matrix" }] })),
            ),
            "todo" => (json!({ "items": ["Milk", { "text": "Bread", "done": true }, "Eggs", "Coffee", "Rice", "Lemons", "Soap", "Tea"] }), None),
            "countdown" => (json!({ "to": "2026-12-24T18:00", "label": "Holidays" }), None),
            "quote" => (json!({ "text": "Simplicity is prerequisite for reliability.", "by": "Edsger Dijkstra" }), None),
            "note" => (json!({ "text": "Call the bank before Friday." }), None),
            "contact" => (json!({ "name": "Ada Lovelace", "role": "Engineer", "email": "ada@example.com", "phone": "+44 20 7946 0000" }), None),
            "metric" => (
                json!({ "value": "visitors.today", "label": "Visitors", "previous": "visitors.yesterday", "series": "visitors.week" }),
                Some(json!({ "visitors": { "today": 1204, "yesterday": 1100, "week": [900, 1000, 950, 1100, 1204] } })),
            ),
            "calculator" => (json!({}), None),
            "quicknote" => (json!({ "file": "~/Notes/inbox.md" }), Some(json!({ "text": "- milk\n- call Ada", "lines": ["- milk", "- call Ada"], "tail": ["- milk", "- call Ada"], "count": 2 }))),
            "tasks" => (json!({}), None),
            "pomodoro" => (json!({ "minutes": 25 }), None),
            other => panic!("no sample for {other}"),
        }
    }

    pub(crate) fn expanded(name: &str, size: &str) -> (Expansion, Option<Value>) {
        let r = find(name).unwrap();
        let (fields, data) = sample(name);
        let source = r.default_source(&json!({ "fields": fields })).or_else(|| data.as_ref().map(|_| json!({ "command": "x" })));
        let args = json!({ "recipe": name, "fields": fields, "size": size });
        let e = expand(r, &args, source.is_some(), data.as_ref()).unwrap_or_else(|e| panic!("{name} {size}: {e}"));
        (e, data)
    }

    /// Every recipe at every size it is designed for: valid, clean of every taste rule, and full.
    #[test]
    fn every_recipe_size_is_valid_and_full() {
        for r in RECIPES {
            for size in r.sizes {
                let (e, _) = expanded(r.name, size);
                assert_eq!(&e.size, size, "{}", r.name);
                let mut spec = e.spec.clone();
                let mut fixed = Vec::new();
                taste::repair(&mut spec, "spec", &mut fixed);
                assert!(fixed.is_empty(), "{} {size}: {fixed:?}", r.name);
                let report = Report::check(&spec, "spec");
                assert!(report.errors.is_empty(), "{} {size}: {:?}\n{spec:#}", r.name, report.errors);
                let cx = crate::spec::TileContext { title: "Tile", size, material: Some("glass"), source_every: Some(600), data_file: false };
                let lints: Vec<String> = crate::spec::lint_tile(&report, &cx).into_iter().filter(|l| !l.starts_with("LANG")).collect();
                assert!(lints.is_empty(), "{} {size}: {lints:?}", r.name);
                let v = taste::judge(&spec, "spec", size, true);
                assert!(v.errors.is_empty() && v.lints.is_empty() && v.size == *size, "{} {size}: {v:?}\n{spec:#}", r.name);
            }
        }
    }

    /// Every recipe size is a renderer fixture (os-genui/fixtures/components/recipe-*.json), so the sheet
    /// example draws them all: `cargo run --example sheet -- OUT recipe-`. OS_UPDATE_FIXTURES=1 rewrites
    /// them after a recipe changes.
    #[test]
    fn renderer_fixtures_match_the_recipes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../os-genui/fixtures/components");
        let update = std::env::var_os("OS_UPDATE_FIXTURES").is_some();
        for r in RECIPES {
            for size in r.sizes {
                let (e, data) = expanded(r.name, size);
                let mut fixture = json!({ "size": size, "spec": e.spec });
                if let Some(d) = data {
                    fixture["data"] = d;
                }
                let path = dir.join(format!("recipe-{}-{size}.json", r.name));
                let text = serde_json::to_string_pretty(&fixture).unwrap() + "
";
                if update {
                    std::fs::write(&path, &text).unwrap();
                }
                let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
                assert!(on_disk == text, "{} is stale; run the tests with OS_UPDATE_FIXTURES=1", path.display());
            }
        }
    }

    #[test]
    fn weather_defaults_follow_the_data() {
        let (e, _) = expanded("weather", "3x2");
        let text = e.spec.to_string();
        for p in ["current.temperature_2m|round", "\"weather\":\"{{current.weather_code}}\"", "hourly.time|take:12|time", "daily.temperature_2m_min[0]|round"] {
            assert!(text.contains(p), "{p}: {text}");
        }
        assert!(e.notes[0].starts_with("fields from the data: temp = current.temperature_2m"), "{:?}", e.notes);
        // A source without hourly data: no chart, and the details fill the tile instead.
        let r = find("weather").unwrap();
        let data = json!({ "temp": 7.4, "feels": 2.8, "humidity": 75, "wind": 20.9, "desc": "Kapalı" });
        let args = json!({ "fields": { "temp": "temp", "feels": "feels", "humidity": "humidity", "wind": "wind", "condition": "desc" } });
        let e = expand(r, &args, true, Some(&data)).unwrap();
        assert!(!e.spec.to_string().contains("Chart"));
        assert!(e.spec.to_string().contains("{{desc}}"));
    }

    #[test]
    fn fields_are_checked_against_the_data() {
        let r = find("weather").unwrap();
        let data = json!({ "now": { "t": 3 } });
        let err = expand(r, &json!({ "fields": { "temp": "now.temp" } }), true, Some(&data)).err().unwrap();
        assert!(err.contains("now.temp") && err.contains("keys now"), "{err}");
        let err = expand(r, &json!({ "fields": { "tmp": "now.t" } }), true, Some(&data)).err().unwrap();
        assert!(err.contains("no field \"tmp\""), "{err}");
        let e = expand(r, &json!({ "fields": { "temp": "now.t", "feels": "now.f" } }), true, Some(&data)).unwrap();
        assert!(e.notes.iter().any(|n| n.contains("feels left out")), "{:?}", e.notes);
        // Without a source the fields are the values.
        let e = expand(r, &json!({ "fields": { "temp": 21.6 }, "size": "1x1" }), false, None).unwrap();
        assert_eq!(e.spec["props"]["value"], "22°");
    }

    #[test]
    fn sizes_map_to_the_nearest_design() {
        let r = find("agenda").unwrap();
        assert_eq!(pick_size(r, "1x1"), "2x1");
        assert_eq!(pick_size(r, "6x1"), "6x1");
        assert_eq!(pick_size(r, "4x2"), "4x2");
        assert_eq!(pick_size(r, "1x2"), "2x2");
        assert_eq!(pick_size(r, ""), "2x2");
        assert_eq!(pick_size(find("note").unwrap(), "1x1"), "2x1");
    }
}

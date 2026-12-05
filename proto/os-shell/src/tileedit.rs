//! The tile edit sheet: the user's own way to change any tile, the same gesture and the same layout for
//! every one of them, so nothing about a tile needs the agent.
//!
//! Opening it: the tile menu's first row (Edit…), a double click on the tile's header, E on the focused
//! or selected tile, the edit key in edit mode, or a key inside the tile (`edit` on a Button or a
//! Calendar day: os-genui `Local::Edit`) which opens it at one field.
//!
//! One pattern: a side sheet on the desktop's right edge (the left one when the tile sits under it), so
//! the tile itself stays in view and is the live preview. The sheet is a settings form in a fixed order:
//! CONTENT (the tile's own data), LOOK (title, size, hue, pin), SOURCE (where its data comes from) and
//! ADVANCED (an agent tile's spec as JSON, and asking the agent as the secondary way). The Done key is
//! always in the header's right corner. The form comes from os-mcp (`os-mcp tile-form`, tileform.rs),
//! generated from the kit's typed params and the state the tile's actions keep, so every tile gets the
//! same controls: a line for text, a stepper for a number, rows for a list (label and address for
//! links, a tick for records), a segmented row for a choice.
//!
//! Behaviour: every change is drawn in the tile at once (`os-mcp tile-edit` with `preview`: nothing is
//! written), and closing saves it as one history version (the same edit without `preview`), so revert,
//! the ledger's undo and the agent see one step. Esc or Done closes; a field the checks refuse stays red
//! and the sheet stays open. Ctrl+Z undoes the sheet's last change (a text field undoes its own typing
//! first). Tab and Shift+Tab walk the stops top to bottom, Enter confirms a field and goes on, Space or
//! Enter presses a key, Left/Right pick in a segmented row, Alt+Up/Down move a row, Alt+Backspace removes
//! it. A changed agent command is saved like any edit, and the tile asks ALLOW before it runs it, the
//! same as any command the agent writes (cmdgate.rs).
use crate::i18n;
use crate::Shell;
use gpui::{Context, Entity};
use os_ui::input::TextInput;
use os_ui::style::Plate;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------------------------
// The model: what the sheet edits and how keys move through it (no GPUI: tested below)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Text,
    Num,
    List,
    Links,
    Choice(Vec<String>),
    Records { field: String, tick: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
/// Where a form field is drawn (LOOK and ADVANCED are the sheet's own).
pub(crate) enum Section {
    Content,
    Source,
}

/// One field of the form.
#[derive(Clone, Debug)]
pub(crate) struct Def {
    /// `params.<name>` or `state.<name>`.
    pub key: String,
    pub name: String,
    pub section: Section,
    pub kind: Kind,
    /// How a text is checked: url, repo, zone, datetime, image (a picture file), folder (one under ~)
    /// or nothing.
    pub check: String,
    pub required: bool,
}

/// Where an agent tile's data comes from (a kit's is its own: changed through its params).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Source {
    pub kind: String,
    pub text: String,
    pub every: Value,
    pub own: bool,
}

/// One stop of the keyboard walk, top to bottom. Text stops are TextInputs (keyed); the others are keys
/// the sheet draws and presses itself.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stop {
    Text(String),
    Choice(String),
    /// A list's add key (its field key).
    Add(String),
    /// A record's tick (`state.<name>.<i>`).
    Tick(String),
    /// Remove the calendar day's reminder (its id).
    Unremind(String),
    Pin,
    /// Unlocks an agent command for editing.
    Change,
    Ask,
    Done,
}

impl Stop {
    pub(crate) fn is_text(&self) -> bool {
        matches!(self, Stop::Text(_))
    }

    /// The field a stop belongs to (`params.links` for `params.links.2.url`).
    fn field(&self) -> &str {
        let k = match self {
            Stop::Text(k) | Stop::Choice(k) | Stop::Add(k) | Stop::Tick(k) => k.as_str(),
            _ => "",
        };
        let mut parts = k.splitn(3, '.');
        match (parts.next(), parts.next()) {
            (Some(a @ ("params" | "state")), Some(b)) => &k[..a.len() + 1 + b.len()],
            _ => k,
        }
    }
}

/// What a key did.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Effect {
    /// The key was the sheet's.
    pub taken: bool,
    /// The values changed: draw a new preview.
    pub changed: bool,
    /// Close (and save).
    pub close: bool,
    /// The focus moved (the shell moves the keyboard).
    pub moved: bool,
    pub pin: bool,
    pub ask: bool,
    /// Remove this reminder; add the day's typed one.
    pub unremind: Option<String>,
}

/// The sheet's values at one moment (the undo stack's entries).
#[derive(Clone, Debug, PartialEq)]
struct Snap {
    vals: Vec<Value>,
    title: String,
    plate: Option<String>,
    spec: Option<String>,
    source_text: String,
}

/// The form a tile opens on and what the user made of it.
pub(crate) struct Form {
    pub defs: Vec<Def>,
    pub vals: Vec<Value>,
    orig: Snap,
    pub title: String,
    pub plate: Option<String>,
    pub source: Option<Source>,
    /// An agent command unlocked for editing (CHANGE was pressed).
    pub source_open: bool,
    pub source_text: String,
    pub spec: Option<String>,
    pub writes_itself: bool,
    /// The sizes the tile has a design for (Look), as "2x1".
    pub sizes: Vec<String>,
    pub size: String,
    pub pinned: bool,
    /// A calendar day's reminders (`day:YYYY-MM-DD`): the day, its reminders (id, "HH:MM", text).
    pub day: Option<(String, Vec<(String, String, String)>)>,
    pub day_time: String,
    pub day_text: String,
    pub focus: usize,
    undo: Vec<Snap>,
    /// The field the typing since the last undo step is in.
    typing: Option<String>,
}

fn kind_of(f: &Value) -> Kind {
    match f["kind"].as_str().unwrap_or("text") {
        "num" => Kind::Num,
        "list" => Kind::List,
        "links" => Kind::Links,
        "choice" => Kind::Choice(f["options"].as_array().into_iter().flatten().filter_map(|o| o.as_str().map(str::to_string)).collect()),
        "records" => Kind::Records { field: f["field"].as_str().unwrap_or("text").to_string(), tick: f["tick"].as_str().map(str::to_string) },
        _ => Kind::Text,
    }
}

/// A number as the user reads and types it: no trailing .0.
pub(crate) fn num_text(v: &Value) -> String {
    match v.as_f64() {
        Some(n) if n.fract() == 0.0 => format!("{}", n as i64),
        Some(n) => n.to_string(),
        None => v.as_str().unwrap_or("").to_string(),
    }
}

/// A web address the sheet accepts: https://, a host with a dot, no spaces (tileform.rs `url_ok`).
pub(crate) fn url_ok(u: &str) -> bool {
    let Some(rest) = u.trim().strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !rest.chars().any(char::is_whitespace)
}

/// A picture file a tile may show: under ~ with a picture's extension (os-mcp's picture_ok).
pub(crate) fn image_ok(f: &str) -> bool {
    let ext = f.rsplit('.').next().unwrap_or("").to_lowercase();
    (f.starts_with("~/") || f.starts_with('/')) && !f.contains("/../") && PICTURE_EXTENSIONS.contains(&ext.as_str())
}

const PICTURE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

/// What a picker field offers: the picture files (newest first, as ~/…) for an image field, the
/// folders of the picture folder (as paths under ~) for a folder field. Three folders deep, nothing
/// hidden, at most 100.
pub(crate) fn picture_picks(home: &std::path::Path, check: &str) -> Vec<String> {
    let root = os_genui::image::pictures_dir(home);
    let under_home = |p: &std::path::Path| p.strip_prefix(home).ok().map(|r| r.to_string_lossy().into_owned());
    let (mut files, mut folders): (Vec<(std::time::SystemTime, String)>, Vec<String>) = (Vec::new(), Vec::new());
    let mut stack = vec![(root.clone(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let (path, Ok(meta)) = (e.path(), e.metadata()) else { continue };
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                if depth < 2 {
                    stack.push((path.clone(), depth + 1));
                }
                folders.extend(under_home(&path));
            } else if path.extension().is_some_and(|x| PICTURE_EXTENSIONS.contains(&x.to_string_lossy().to_lowercase().as_str())) {
                files.extend(under_home(&path).map(|r| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), format!("~/{r}"))));
            }
        }
    }
    if check == "folder" {
        // The picture folder itself first, then its folders by name.
        folders.sort();
        return under_home(&root).filter(|_| root.is_dir()).into_iter().chain(folders).take(100).collect();
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    files.into_iter().map(|f| f.1).take(100).collect()
}

/// owner/name, as gh takes it.
pub(crate) fn repo_ok(r: &str) -> bool {
    let ok = |s: &str, max: usize| !s.is_empty() && s.len() <= max && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    r.split_once('/').is_some_and(|(o, n)| ok(o, 39) && ok(n, 100))
}

impl Form {
    /// The form os-mcp printed for a tile; `sizes`, `size` and `pinned` are the shell's.
    pub(crate) fn from_json(v: &Value, sizes: Vec<String>, size: String, pinned: bool) -> Form {
        let mut defs = Vec::new();
        let mut vals = Vec::new();
        for f in v["fields"].as_array().into_iter().flatten() {
            let kind = kind_of(f);
            let section = if f["section"] == "source" { Section::Source } else { Section::Content };
            let val = match &kind {
                Kind::Num => json!(num_text(&f["value"])),
                Kind::Text | Kind::Choice(_) => json!(f["value"].as_str().map(str::to_string).unwrap_or_else(|| num_text(&f["value"]))),
                _ => f["value"].as_array().cloned().map(Value::Array).unwrap_or(json!([])),
            };
            defs.push(Def {
                key: f["key"].as_str().unwrap_or("").to_string(),
                name: f["name"].as_str().unwrap_or("").to_string(),
                section,
                kind,
                check: f["check"].as_str().unwrap_or("").to_string(),
                required: f["required"].as_bool().unwrap_or(false),
            });
            vals.push(val);
        }
        let source = v["source"].as_object().map(|s| Source {
            kind: s.get("kind").and_then(Value::as_str).unwrap_or("").to_string(),
            text: s.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            every: s.get("every").cloned().unwrap_or(Value::Null),
            own: s.get("own").and_then(Value::as_bool).unwrap_or(true),
        });
        let title = v["title"].as_str().unwrap_or("").to_string();
        let plate = v["plate"].as_str().map(str::to_string);
        let spec = v["spec"].as_str().map(str::to_string);
        let source_text = source.as_ref().map(|s| s.text.clone()).unwrap_or_default();
        let orig = Snap { vals: vals.clone(), title: title.clone(), plate: plate.clone(), spec: spec.clone(), source_text: source_text.clone() };
        Form {
            defs,
            vals,
            orig,
            title,
            plate,
            source,
            source_open: false,
            source_text,
            spec,
            writes_itself: v["writes_itself"].as_bool().unwrap_or(false),
            sizes,
            size,
            pinned,
            day: None,
            day_time: "09:00".into(),
            day_text: String::new(),
            focus: 0,
            undo: Vec::new(),
            typing: None,
        }
    }

    fn snap(&self) -> Snap {
        Snap { vals: self.vals.clone(), title: self.title.clone(), plate: self.plate.clone(), spec: self.spec.clone(), source_text: self.source_text.clone() }
    }

    fn restore(&mut self, s: Snap) {
        (self.vals, self.title, self.plate, self.spec, self.source_text) = (s.vals, s.title, s.plate, s.spec, s.source_text);
    }

    fn def(&self, field: &str) -> Option<usize> {
        self.defs.iter().position(|d| d.key == field)
    }

    /// The stops, top to bottom: CONTENT, LOOK, SOURCE, ADVANCED, then Done.
    pub(crate) fn stops(&self) -> Vec<Stop> {
        let mut out = Vec::new();
        if let Some((_, list)) = &self.day {
            out.extend(list.iter().map(|(id, ..)| Stop::Unremind(id.clone())));
            out.push(Stop::Text("day.time".into()));
            out.push(Stop::Text("day.text".into()));
        }
        let fields = |section: Section, out: &mut Vec<Stop>| {
            for (d, v) in self.defs.iter().zip(&self.vals).filter(|(d, _)| d.section == section) {
                let n = v.as_array().map_or(0, Vec::len);
                match &d.kind {
                    Kind::Text | Kind::Num => out.push(Stop::Text(d.key.clone())),
                    Kind::Choice(_) => out.push(Stop::Choice(d.key.clone())),
                    Kind::List => {
                        out.extend((0..n).map(|i| Stop::Text(format!("{}.{i}", d.key))));
                        out.push(Stop::Add(d.key.clone()));
                    }
                    Kind::Links => {
                        for i in 0..n {
                            out.push(Stop::Text(format!("{}.{i}.label", d.key)));
                            out.push(Stop::Text(format!("{}.{i}.url", d.key)));
                        }
                        out.push(Stop::Add(d.key.clone()));
                    }
                    Kind::Records { tick, .. } => {
                        for i in 0..n {
                            if tick.is_some() {
                                out.push(Stop::Tick(format!("{}.{i}", d.key)));
                            }
                            out.push(Stop::Text(format!("{}.{i}", d.key)));
                        }
                        out.push(Stop::Add(d.key.clone()));
                    }
                }
            }
        };
        fields(Section::Content, &mut out);
        out.push(Stop::Text("title".into()));
        if self.sizes.len() > 1 {
            out.push(Stop::Choice("size".into()));
        }
        out.push(Stop::Choice("hue".into()));
        out.push(Stop::Pin);
        fields(Section::Source, &mut out);
        if self.source.as_ref().is_some_and(|s| !s.own && s.kind != "collection") {
            out.push(if self.source_open { Stop::Text("source.text".into()) } else { Stop::Change });
        }
        if self.spec.is_some() {
            out.push(Stop::Text("spec".into()));
        }
        out.push(Stop::Ask);
        out.push(Stop::Done);
        out
    }

    pub(crate) fn current(&self) -> Stop {
        let s = self.stops();
        s.get(self.focus.min(s.len().saturating_sub(1))).cloned().unwrap_or(Stop::Done)
    }

    /// Puts the focus on a stop (or the first stop of a field); false when there is none.
    pub(crate) fn focus_on(&mut self, key: &str) -> bool {
        let stops = self.stops();
        let at = stops.iter().position(|s| matches!(s, Stop::Text(k) | Stop::Choice(k) | Stop::Add(k) | Stop::Tick(k) if k == key)).or_else(|| stops.iter().position(|s| s.field() == key));
        match at {
            Some(i) => {
                self.focus = i;
                true
            }
            None => false,
        }
    }

    /// The text a text stop shows.
    pub(crate) fn text(&self, key: &str) -> String {
        match key {
            "title" => return self.title.clone(),
            "spec" => return self.spec.clone().unwrap_or_default(),
            "source.text" => return self.source_text.clone(),
            "day.time" => return self.day_time.clone(),
            "day.text" => return self.day_text.clone(),
            _ => {}
        }
        let Some((i, rest)) = self.locate(key) else { return String::new() };
        let v = &self.vals[i];
        match (&self.defs[i].kind, rest.as_slice()) {
            (Kind::Text | Kind::Num, []) => v.as_str().unwrap_or("").to_string(),
            (Kind::List, [n]) => v[*n].as_str().unwrap_or("").to_string(),
            (Kind::Links, [n, part]) if *part == 0 => v[*n]["label"].as_str().unwrap_or("").to_string(),
            (Kind::Links, [n, _]) => v[*n]["url"].as_str().unwrap_or("").to_string(),
            (Kind::Records { field, .. }, [n]) => v[*n][field.as_str()].as_str().unwrap_or("").to_string(),
            _ => String::new(),
        }
    }

    /// The def a key belongs to and its row (and part: 0 label, 1 url) indices.
    fn locate(&self, key: &str) -> Option<(usize, Vec<usize>)> {
        let i = self.defs.iter().position(|d| key == d.key || key.starts_with(&format!("{}.", d.key)))?;
        let rest = key[self.defs[i].key.len()..].trim_start_matches('.');
        let parts = rest.split('.').filter(|p| !p.is_empty()).map(|p| match p {
            "label" => Some(0),
            "url" => Some(1),
            n => n.parse().ok(),
        });
        Some((i, parts.collect::<Option<Vec<usize>>>()?))
    }

    /// The user typed into a text stop. The first change in a field after another one is an undo step.
    pub(crate) fn set_text(&mut self, key: &str, text: &str) -> bool {
        if self.text(key) == text {
            return false;
        }
        if self.typing.as_deref() != Some(key) && !key.starts_with("day.") {
            self.undo.push(self.snap());
            self.typing = Some(key.to_string());
        }
        match key {
            "title" => self.title = text.to_string(),
            "spec" => self.spec = Some(text.to_string()),
            "source.text" => self.source_text = text.to_string(),
            "day.time" => self.day_time = text.to_string(),
            "day.text" => self.day_text = text.to_string(),
            _ => {
                let Some((i, rest)) = self.locate(key) else { return false };
                let kind = self.defs[i].kind.clone();
                let v = &mut self.vals[i];
                match (kind, rest.as_slice()) {
                    (Kind::Text | Kind::Num, []) => *v = json!(text),
                    (Kind::List, [n]) => v[*n] = json!(text),
                    (Kind::Links, [n, 0]) => v[*n]["label"] = json!(text),
                    (Kind::Links, [n, _]) => v[*n]["url"] = json!(text),
                    (Kind::Records { field, .. }, [n]) => v[*n][field.as_str()] = json!(text),
                    _ => return false,
                }
            }
        }
        !key.starts_with("day.")
    }

    /// A structural change (a row, a choice, a tick): one undo step.
    pub(crate) fn step(&mut self) {
        self.undo.push(self.snap());
        self.typing = None;
    }

    pub(crate) fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(s) => {
                self.restore(s);
                self.typing = None;
                let n = self.stops().len();
                self.focus = self.focus.min(n.saturating_sub(1));
                true
            }
            None => false,
        }
    }

    /// A new empty row at the end of a list field; the focus goes to its first text.
    pub(crate) fn add_row(&mut self, field: &str) -> bool {
        let Some(i) = self.def(field) else { return false };
        self.step();
        let row = match &self.defs[i].kind {
            Kind::List => json!(""),
            Kind::Links => json!({ "label": "", "url": "https://" }),
            Kind::Records { field, tick } => {
                let mut r = Map::new();
                r.insert(field.clone(), json!(""));
                if let Some(t) = tick {
                    r.insert(t.clone(), json!(false));
                }
                Value::Object(r)
            }
            _ => return false,
        };
        let Some(list) = self.vals[i].as_array_mut() else { return false };
        list.push(row);
        let n = list.len() - 1;
        let first = match self.defs[i].kind {
            Kind::Links => format!("{field}.{n}.label"),
            _ => format!("{field}.{n}"),
        };
        self.focus_on(&first);
        true
    }

    /// The row a key is in: (def, row).
    fn row_of(&self, key: &str) -> Option<(usize, usize)> {
        let (i, rest) = self.locate(key)?;
        matches!(self.defs[i].kind, Kind::List | Kind::Links | Kind::Records { .. }).then_some(())?;
        Some((i, *rest.first()?))
    }

    pub(crate) fn remove_row(&mut self, key: &str) -> bool {
        let Some((i, n)) = self.row_of(key) else { return false };
        self.step();
        if let Some(list) = self.vals[i].as_array_mut() {
            list.remove(n);
        }
        let len = self.vals[i].as_array().map_or(0, Vec::len);
        let field = self.defs[i].key.clone();
        if len == 0 || !self.focus_on(&match self.defs[i].kind {
            Kind::Links => format!("{field}.{}.label", n.min(len.saturating_sub(1))),
            _ => format!("{field}.{}", n.min(len.saturating_sub(1))),
        }) {
            self.focus_on(&field);
        }
        true
    }

    /// Moves a row up (-1) or down (+1); the focus moves with it.
    pub(crate) fn move_row(&mut self, key: &str, by: isize) -> bool {
        let Some((i, n)) = self.row_of(key) else { return false };
        let len = self.vals[i].as_array().map_or(0, Vec::len);
        let to = n as isize + by;
        if to < 0 || to as usize >= len {
            return false;
        }
        self.step();
        if let Some(list) = self.vals[i].as_array_mut() {
            list.swap(n, to as usize);
        }
        let field = &self.defs[i].key;
        let moved = key.replacen(&format!("{field}.{n}"), &format!("{field}.{to}"), 1);
        self.focus_on(&moved);
        true
    }

    pub(crate) fn toggle_tick(&mut self, key: &str) -> bool {
        let Some((i, n)) = self.row_of(key) else { return false };
        let Kind::Records { tick: Some(t), .. } = self.defs[i].kind.clone() else { return false };
        self.step();
        let on = self.vals[i][n][t.as_str()].as_bool().unwrap_or(false);
        self.vals[i][n][t.as_str()] = json!(!on);
        true
    }

    /// The options of a choice stop and the chosen one.
    pub(crate) fn choice(&self, key: &str) -> (Vec<String>, String) {
        match key {
            "size" => (self.sizes.clone(), self.size.clone()),
            // "" is no hue of its own.
            "hue" => (std::iter::once(String::new()).chain(Plate::ALL.iter().map(|p| p.key().to_string())).collect(), self.plate.clone().unwrap_or_default()),
            _ => match self.def(key) {
                Some(i) => match &self.defs[i].kind {
                    Kind::Choice(o) => (o.clone(), self.vals[i].as_str().unwrap_or("").to_string()),
                    _ => (Vec::new(), String::new()),
                },
                None => (Vec::new(), String::new()),
            },
        }
    }

    /// Picks an option of a choice stop. Size is the layout's (the shell applies it at once).
    pub(crate) fn pick(&mut self, key: &str, value: &str) -> bool {
        let (_, now) = self.choice(key);
        if now == value {
            return false;
        }
        match key {
            "size" => {
                self.size = value.to_string();
                return true;
            }
            "hue" => {
                self.step();
                self.plate = (!value.is_empty()).then(|| value.to_string());
            }
            _ => {
                let Some(i) = self.def(key) else { return false };
                self.step();
                self.vals[i] = json!(value);
            }
        }
        true
    }

    fn pick_by(&mut self, key: &str, by: isize) -> bool {
        let (opts, now) = self.choice(key);
        if opts.is_empty() {
            return false;
        }
        let at = opts.iter().position(|o| *o == now).map_or(0, |a| a as isize);
        let next = (at + by).rem_euclid(opts.len() as isize) as usize;
        self.pick(key, &opts[next].clone())
    }

    /// A key while the sheet is open (`alt`: the Alt modifier; `ctrl`: Ctrl). Text stops leave their own
    /// editing keys to the TextInput: only Tab, Alt+arrows and Alt+Backspace are the sheet's there.
    pub(crate) fn key(&mut self, key: &str, shift: bool, alt: bool, ctrl: bool) -> Effect {
        let mut e = Effect { taken: true, ..Effect::default() };
        let stops = self.stops();
        let n = stops.len().max(1);
        let cur = self.current();
        let row_key = match &cur {
            Stop::Text(k) | Stop::Tick(k) => Some(k.clone()),
            _ => None,
        };
        match key {
            "tab" => {
                self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n };
                self.typing = None;
                e.moved = true;
            }
            "up" | "down" if alt => {
                if let Some(k) = row_key {
                    e.changed = self.move_row(&k, if key == "up" { -1 } else { 1 });
                    e.moved = e.changed;
                }
            }
            "backspace" if alt => {
                if let Some(k) = row_key {
                    e.changed = self.remove_row(&k);
                    e.moved = e.changed;
                }
            }
            _ if cur.is_text() => {
                // The field edits itself (Enter and Esc reach the sheet as the input's events).
                e.taken = false;
            }
            "z" if ctrl && !shift => {
                e.changed = self.undo();
                e.moved = e.changed;
            }
            "escape" => e.close = true,
            "left" | "right" => {
                if let Stop::Choice(k) = &cur {
                    e.changed = self.pick_by(k, if key == "left" { -1 } else { 1 });
                }
            }
            "up" => {
                self.focus = (self.focus + n - 1) % n;
                e.moved = true;
            }
            "down" => {
                self.focus = (self.focus + 1) % n;
                e.moved = true;
            }
            "enter" | "space" => match cur {
                Stop::Add(k) => {
                    e.changed = self.add_row(&k);
                    e.moved = true;
                }
                Stop::Tick(k) => e.changed = self.toggle_tick(&k),
                Stop::Choice(k) if key == "space" => e.changed = self.pick_by(&k, 1),
                Stop::Choice(_) => {
                    self.focus = (self.focus + 1) % n;
                    e.moved = true;
                }
                Stop::Pin => e.pin = true,
                Stop::Change => {
                    self.source_open = true;
                    e.moved = true;
                }
                Stop::Ask => e.ask = true,
                Stop::Unremind(id) => e.unremind = Some(id),
                Stop::Done => e.close = true,
                Stop::Text(_) => {}
            },
            _ => e.taken = !ctrl,
        }
        e
    }

    /// Enter in a text stop: the field is confirmed and the focus goes on (Enter in the last row of a
    /// list adds the next row).
    pub(crate) fn confirm(&mut self) {
        self.typing = None;
        let n = self.stops().len().max(1);
        self.focus = (self.focus + 1) % n;
    }

    /// What the sheet says is wrong, by stop key, before anything is sent (os-mcp checks again).
    pub(crate) fn problems(&self) -> BTreeMap<String, &'static str> {
        let mut out = BTreeMap::new();
        if self.title.trim().is_empty() {
            out.insert("title".into(), "te_err_title");
        }
        for (d, v) in self.defs.iter().zip(&self.vals) {
            match &d.kind {
                Kind::Num => {
                    let t = v.as_str().unwrap_or("").trim();
                    if !t.is_empty() && t.parse::<f64>().is_err() {
                        out.insert(d.key.clone(), "te_err_num");
                    }
                }
                Kind::Text => {
                    let t = v.as_str().unwrap_or("").trim();
                    let bad = match d.check.as_str() {
                        "url" => !t.is_empty() && !url_ok(t),
                        "repo" => !t.is_empty() && !repo_ok(t),
                        "image" => !t.is_empty() && !image_ok(t),
                        _ => false,
                    };
                    if bad {
                        out.insert(d.key.clone(), match d.check.as_str() { "url" => "te_err_url", "image" => "te_err_image", _ => "te_err_repo" });
                    } else if d.required && t.is_empty() {
                        out.insert(d.key.clone(), "te_err_empty");
                    }
                }
                Kind::Links => {
                    for (i, r) in v.as_array().into_iter().flatten().enumerate() {
                        let (label, url) = (r["label"].as_str().unwrap_or("").trim(), r["url"].as_str().unwrap_or("").trim());
                        if url.is_empty() || url == "https://" {
                            if !label.is_empty() {
                                out.insert(format!("{}.{i}.url", d.key), "te_err_url");
                            }
                            continue;
                        }
                        if label.is_empty() {
                            out.insert(format!("{}.{i}.label", d.key), "te_err_label");
                        }
                        if !url_ok(url) {
                            out.insert(format!("{}.{i}.url", d.key), "te_err_url");
                        }
                    }
                }
                Kind::List if d.check == "zone" => {
                    for (i, z) in v.as_array().into_iter().flatten().enumerate() {
                        let z = z.as_str().unwrap_or("").trim();
                        if !z.is_empty() && !(z.contains('/') && z.chars().all(|c| c.is_ascii_alphanumeric() || "_+-/".contains(c))) {
                            out.insert(format!("{}.{i}", d.key), "te_err_zone");
                        }
                    }
                }
                Kind::Records { field, .. } => {
                    for (i, r) in v.as_array().into_iter().flatten().enumerate() {
                        if r[field.as_str()].as_str().unwrap_or("").trim().is_empty() {
                            out.insert(format!("{}.{i}", d.key), "te_err_empty");
                        }
                    }
                }
                _ => {}
            }
            if d.required && matches!(d.kind, Kind::List | Kind::Links) && self.clean(d, v).as_array().is_some_and(Vec::is_empty) {
                out.entry(d.key.clone()).or_insert("te_err_empty");
            }
        }
        out
    }

    /// A field's value as it is sent: list rows left empty dropped, a number a number.
    fn clean(&self, d: &Def, v: &Value) -> Value {
        match &d.kind {
            Kind::Num => v.as_str().and_then(|t| t.trim().parse::<f64>().ok()).map_or(Value::Null, |n| if n.fract() == 0.0 { json!(n as i64) } else { json!(n) }),
            Kind::Text => json!(v.as_str().unwrap_or("").trim()),
            Kind::List => Value::Array(v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::trim)).filter(|s| !s.is_empty()).map(|s| json!(s)).collect()),
            Kind::Links => Value::Array(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| !(r["label"].as_str().unwrap_or("").trim().is_empty() && matches!(r["url"].as_str().unwrap_or("").trim(), "" | "https://")))
                    .map(|r| {
                        let mut r = r.clone();
                        for k in ["label", "url"] {
                            r[k] = json!(r[k].as_str().unwrap_or("").trim());
                        }
                        r
                    })
                    .collect(),
            ),
            _ => v.clone(),
        }
    }

    /// The edit os-mcp's tile-edit takes: only what changed.
    pub(crate) fn edit_json(&self, id: &str, preview: bool) -> Value {
        let mut e = json!({ "id": id });
        if self.title != self.orig.title {
            e["title"] = json!(self.title.trim());
        }
        if self.plate != self.orig.plate {
            e["plate"] = self.plate.as_ref().map_or(Value::Null, |p| json!(p));
        }
        let (mut params, mut state) = (Map::new(), Map::new());
        for (i, d) in self.defs.iter().enumerate() {
            if self.clean(d, &self.vals[i]) == self.clean(d, &self.orig.vals[i]) {
                continue;
            }
            let v = self.clean(d, &self.vals[i]);
            match d.key.split_once('.') {
                Some(("params", name)) => {
                    params.insert(name.to_string(), v);
                }
                Some(("state", name)) => {
                    state.insert(name.to_string(), v);
                }
                _ => {}
            }
        }
        if !params.is_empty() {
            e["params"] = Value::Object(params);
        }
        if !state.is_empty() {
            e["state"] = Value::Object(state);
        }
        if self.spec != self.orig.spec {
            e["spec"] = json!(self.spec.clone().unwrap_or_default());
        }
        if let Some(s) = self.source.as_ref().filter(|_| self.source_text.trim() != self.orig.source_text.trim()) {
            let key = if s.kind == "url" { "url" } else { "command" };
            e["source"] = json!({ key: self.source_text.trim(), "every": s.every });
        }
        if preview {
            e["preview"] = json!(true);
        }
        e
    }

    /// The edit changes the tile (more than its id and the preview flag).
    pub(crate) fn has_edit(&self, id: &str) -> bool {
        self.edit_json(id, false).as_object().is_some_and(|o| o.len() > 1)
    }
}

// ---------------------------------------------------------------------------------------------
// The shell's side: loading, previews, saving, the keyboard and the drawing
// ---------------------------------------------------------------------------------------------

/// Work done off the UI thread.
enum Done {
    Form(Result<Value, String>),
    /// A preview (its number) or a save: the result, or (field, message).
    Preview(u64, Result<Value, (String, String)>),
    Saved(Result<(), (String, String)>),
    Picks(Vec<String>),
    /// A reminder added or removed for the calendar day.
    Day(Result<(), String>),
}

pub(crate) struct Sheet {
    pub id: String,
    pub form: Option<Form>,
    /// The field to open at (a kit param's name, or `day:YYYY-MM-DD`).
    at: Option<String>,
    pub(crate) load_error: Option<String>,
    /// The tile as it was when the sheet opened (put back when the sheet closes without a save).
    orig_view: Value,
    orig_state: Value,
    /// Previews asked for, and whether one is running and another wanted after it.
    asked: u64,
    running: bool,
    stale: bool,
    /// The edit the tile is drawn with now.
    shown: Option<Value>,
    pub saving: bool,
    /// Errors from os-mcp by stop key ("" for the whole tile).
    pub(crate) errors: BTreeMap<String, String>,
    /// What a picker field offers: the user's repos, picture files or picture folders.
    pub(crate) picks: Vec<String>,
    pub(crate) inputs: HashMap<String, Entity<TextInput>>,
    /// The keyboard should go to the surface (a key stop has the focus).
    pub(crate) root_focus: bool,
    /// The text stop that takes the keyboard at the next draw ("": none of them).
    pub(crate) want: Option<String>,
    /// The fields show the form's values again at the next draw (an undo, a reminder added).
    pub(crate) refill: bool,
    done: Arc<Mutex<Vec<Done>>>,
}

fn os_mcp(args: &[&str]) -> Result<Value, String> {
    let out = std::process::Command::new(crate::os_mcp_path()).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Value = serde_json::from_str(text.trim()).unwrap_or(Value::Null);
    if out.status.success() {
        Ok(v)
    } else if v.get("error").is_some() {
        Err(v.to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("os-mcp failed").to_string())
    }
}

/// An os-mcp failure as (stop key, message): its field is a param key or `title`, `spec`, ...
fn failure(e: String) -> (String, String) {
    match serde_json::from_str::<Value>(&e) {
        Ok(v) if v.get("error").is_some() => (v["field"].as_str().unwrap_or("").to_string(), v["error"].as_str().unwrap_or("").to_string()),
        _ => (String::new(), e),
    }
}

fn spawn(done: &Arc<Mutex<Vec<Done>>>, work: impl FnOnce() -> Done + Send + 'static) {
    let done = done.clone();
    std::thread::spawn(move || {
        let d = work();
        done.lock().unwrap_or_else(|e| e.into_inner()).push(d);
        crate::wake::poke();
    });
}

/// A field's label: its words in the UI language, else its param name made readable.
pub(crate) fn label_of(name: &str) -> String {
    i18n::t_opt(&format!("tp_{name}")).map_or_else(|| name.replace('_', " "), str::to_string)
}

/// The reminders of a day ("YYYY-MM-DD"): (id, "HH:MM", text), earliest first.
fn day_reminders(day: &str) -> Vec<(String, String, String)> {
    use chrono::TimeZone;
    let mut out: Vec<(u64, String, String, String)> = crate::reminders::upcoming()
        .into_iter()
        .filter_map(|r| {
            let at = chrono::Local.timestamp_opt(r.at as i64, 0).single()?;
            (at.format("%Y-%m-%d").to_string() == day).then(|| (r.at, r.id, at.format("%H:%M").to_string(), r.text))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, id, t, x)| (id, t, x)).collect()
}

impl Shell {
    /// Opens the edit sheet of a tile, at `at` (a param's name, `day:YYYY-MM-DD`) or its top.
    pub(crate) fn open_tile_edit(&mut self, id: &str, at: Option<String>) {
        if !self.canvas.views.contains_key(id) {
            return;
        }
        if self.tile_edit.as_ref().is_some_and(|s| s.id == id) {
            if let (Some(s), Some(at)) = (self.tile_edit.as_mut(), at) {
                s.at = Some(at);
                s.apply_at();
            }
            return;
        }
        // Another tile's sheet: what it changed is saved (it stays open when a field is refused).
        if let Some(old) = self.tile_edit.as_ref() {
            match old.form.as_ref() {
                Some(f) if !f.problems().is_empty() || old.saving => return,
                Some(f) if f.has_edit(&old.id) => {
                    let (other, edit) = (old.id.clone(), f.edit_json(&old.id, false).to_string());
                    std::thread::spawn(move || {
                        if let Err(e) = os_mcp(&["tile-edit", &edit]) {
                            log::warn!("[tile-edit] {other}: {e}");
                        }
                    });
                    self.tile_edit = None;
                    self.desk.focus_input = Some(false);
                }
                _ => self.close_tile_edit(),
            }
        }
        if self.desk.expanded.is_some() {
            self.close_tile();
        }
        self.desk.menu = None;
        self.canvas.keep.touch(id);
        let dir = crate::artifacts_dir().join(id);
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
        let sheet = Sheet {
            id: id.to_string(),
            form: None,
            at,
            load_error: None,
            orig_view: read("view.json"),
            orig_state: read("state.json"),
            asked: 0,
            running: false,
            stale: false,
            shown: None,
            saving: false,
            errors: BTreeMap::new(),
            picks: Vec::new(),
            inputs: HashMap::new(),
            root_focus: true,
            want: None,
            refill: false,
            done: Arc::new(Mutex::new(Vec::new())),
        };
        let id_s = id.to_string();
        spawn(&sheet.done, move || Done::Form(os_mcp(&["tile-form", &id_s])));
        self.tile_edit = Some(sheet);
        self.fx(crate::fx::Fx::MenuOpen, None);
    }

    /// Esc, Done or a click outside: saves what changed (one history version) and closes. With an error
    /// the sheet stays open and says where.
    pub(crate) fn finish_tile_edit(&mut self) {
        let Some(s) = self.tile_edit.as_mut() else { return };
        let Some(f) = s.form.as_ref() else {
            self.close_tile_edit();
            return;
        };
        if s.saving {
            return;
        }
        if !f.problems().is_empty() {
            // The first problem gets the focus; the sheet stays.
            if let Some(k) = f.problems().keys().next().cloned() {
                if let Some(f) = s.form.as_mut() {
                    f.focus_on(&k);
                }
                s.focus_moved();
            }
            return;
        }
        if !f.has_edit(&s.id) {
            self.close_tile_edit();
            return;
        }
        s.saving = true;
        let edit = f.edit_json(&s.id, false).to_string();
        spawn(&s.done, move || Done::Saved(os_mcp(&["tile-edit", &edit]).map(|_| ()).map_err(failure)));
    }

    /// Closes the sheet without saving; the tile is drawn as it is on disk again.
    pub(crate) fn close_tile_edit(&mut self) {
        let Some(s) = self.tile_edit.take() else { return };
        if s.shown.is_some() {
            self.show_tile(&s.id, &s.orig_view, &s.orig_state);
        }
        // The fields go with the sheet; the keyboard goes back to the surface.
        self.desk.focus_input = Some(false);
    }

    /// Draws a tile from a view and a state that are not (yet) on disk: the live preview.
    fn show_tile(&mut self, id: &str, view: &Value, state: &Value) {
        let Some(old) = self.canvas.views.get(id) else { return };
        if view.is_null() {
            return;
        }
        let modified = old.modified;
        let mut v = crate::canvas::view_from(view, id, modified, state.clone());
        v.changed_at = old.changed_at;
        self.canvas.views.insert(id.to_string(), v);
    }

    /// The sheet's work that came back; asks for the next preview when the values changed meanwhile.
    pub(crate) fn tick_tile_edit(&mut self) -> bool {
        let Some(s) = self.tile_edit.as_mut() else { return false };
        let done: Vec<Done> = std::mem::take(&mut *s.done.lock().unwrap_or_else(|e| e.into_inner()));
        if done.is_empty() {
            return false;
        }
        let id = s.id.clone();
        for d in done {
            let Some(s) = self.tile_edit.as_mut() else { return true };
            match d {
                Done::Form(Ok(v)) => {
                    let sizes: Vec<String> = crate::canvas::SIZE_CYCLE.iter().filter(|z| self.resizes_to(&id, **z)).map(|(w, h)| format!("{w}x{h}")).collect();
                    let (w, h) = self.canvas.size_of(&id);
                    let pinned = self.canvas.keep.is_pinned(&id);
                    let s = self.tile_edit.as_mut().expect("checked above");
                    let form = Form::from_json(&v, sizes, format!("{w}x{h}"), pinned);
                    let pick = form.defs.iter().map(|d| d.check.clone()).find(|c| ["repo", "image", "folder"].contains(&c.as_str()));
                    s.form = Some(form);
                    s.apply_at();
                    match pick.as_deref() {
                        Some("repo") => spawn(&s.done, || {
                            let out = std::process::Command::new("gh")
                                .args(["repo", "list", "--limit", "100", "--json", "nameWithOwner", "--jq", ".[].nameWithOwner"])
                                .stdin(std::process::Stdio::null())
                                .output();
                            Done::Picks(out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect()).unwrap_or_default())
                        }),
                        Some(check) => {
                            let check = check.to_string();
                            spawn(&s.done, move || Done::Picks(std::env::var_os("HOME").map(|h| picture_picks(std::path::Path::new(&h), &check)).unwrap_or_default()))
                        }
                        None => {}
                    }
                }
                Done::Form(Err(e)) => s.load_error = Some(e),
                Done::Preview(n, r) => {
                    s.running = false;
                    if n == s.asked {
                        match r {
                            Ok(v) => {
                                s.errors.clear();
                                s.shown = Some(v.clone());
                                self.show_tile(&id, &v["view"], &v["state"]);
                            }
                            Err((field, msg)) => {
                                s.errors = BTreeMap::from([(field, msg)]);
                            }
                        }
                    }
                    if let Some(s) = self.tile_edit.as_mut().filter(|s| s.stale) {
                        s.stale = false;
                        s.preview();
                    }
                }
                Done::Saved(Ok(())) => {
                    // The tile is read from disk again (its view.json changed); the preview is it now.
                    s.shown = None;
                    self.close_tile_edit();
                    self.scan_tiles();
                }
                Done::Saved(Err((field, msg))) => {
                    s.saving = false;
                    s.errors = BTreeMap::from([(field.clone(), msg)]);
                    if let Some(f) = s.form.as_mut() {
                        f.focus_on(&field);
                    }
                    s.focus_moved();
                }
                Done::Picks(list) => s.picks = list,
                Done::Day(r) => {
                    if let Some(f) = s.form.as_mut() {
                        if let Some((day, list)) = f.day.as_mut() {
                            *list = day_reminders(day);
                        }
                        if r.is_ok() {
                            f.day_text.clear();
                            s.refill = true;
                        }
                    }
                    match r {
                        Ok(()) => {
                            s.errors.remove("day.text");
                        }
                        Err(e) => {
                            s.errors.insert("day.text".into(), e);
                        }
                    }
                }
            }
        }
        true
    }

    /// A key while the sheet is open. False: not the sheet's (a text field types it).
    pub(crate) fn tile_edit_key(&mut self, key: &str, shift: bool, alt: bool, ctrl: bool, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.tile_edit.as_mut() else { return false };
        let Some(f) = s.form.as_mut() else {
            if key == "escape" {
                self.close_tile_edit();
            }
            return true;
        };
        let size = f.size.clone();
        let e = f.key(key, shift, alt, ctrl);
        // Left/Right on SIZE: the layout takes it at once, as the size key does.
        if f.size != size {
            let (id, value) = (s.id.clone(), f.size.clone());
            self.hist_mark(&id);
            self.canvas.user_sizes.insert(id, crate::canvas::parse_size(&value));
            self.canvas.save_layout();
            self.hist_moved();
        }
        self.tile_edit_effect(e, cx)
    }

    pub(crate) fn tile_edit_effect(&mut self, e: Effect, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.tile_edit.as_mut() else { return false };
        if e.changed {
            s.preview();
            s.refill = true;
        }
        if e.moved {
            s.focus_moved();
        }
        let id = s.id.clone();
        if e.pin {
            self.canvas.keep.toggle_pin(&id);
            let pinned = self.canvas.keep.is_pinned(&id);
            if let Some(f) = self.tile_edit.as_mut().and_then(|s| s.form.as_mut()) {
                f.pinned = pinned;
            }
        }
        if e.ask {
            self.tile_edit_ask(cx);
        }
        if let Some(r) = e.unremind {
            self.tile_edit_unremind(r);
        }
        if e.close {
            self.finish_tile_edit();
        }
        e.taken
    }

    /// ASK THE AGENT: the composer opens on the tile, the sheet closes (what changed is kept).
    fn tile_edit_ask(&mut self, cx: &mut Context<Self>) {
        let Some((id, title)) = self.tile_edit.as_ref().map(|s| (s.id.clone(), s.form.as_ref().map(|f| f.title.clone()).unwrap_or_default())) else { return };
        self.finish_tile_edit();
        self.open_input();
        let prefill = format!("[{title}, {id}] ");
        self.with_input(cx, move |input, window, cx| input.set_text(prefill, window, cx));
    }

    pub(crate) fn tile_edit_unremind(&mut self, rid: String) {
        let Some(s) = self.tile_edit.as_ref() else { return };
        let call = json!({ "id": rid }).to_string();
        spawn(&s.done, move || Done::Day(os_mcp_tool("cancel_reminder", &call)));
    }

    /// The day's typed reminder, set through `remind`.
    pub(crate) fn tile_edit_remind(&mut self) {
        let Some(s) = self.tile_edit.as_ref() else { return };
        let Some(f) = s.form.as_ref() else { return };
        let Some((day, _)) = f.day.as_ref() else { return };
        let text = f.day_text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let call = json!({ "at": format!("{day} {}", f.day_time.trim()), "text": text }).to_string();
        spawn(&s.done, move || Done::Day(os_mcp_tool("remind", &call)));
    }
}

/// `os-mcp tool <name> <json>`: Ok, or the tool's own words.
fn os_mcp_tool(name: &str, call: &str) -> Result<(), String> {
    let out = std::process::Command::new(crate::os_mcp_path()).args(["tool", name, call]).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("failed").to_string())
    }
}

impl Sheet {
    /// Asks os-mcp for the tile with the sheet's values (one at a time; the newest wins).
    pub(crate) fn preview(&mut self) {
        let Some(f) = self.form.as_ref() else { return };
        if self.running {
            self.stale = true;
            return;
        }
        if !f.has_edit(&self.id) {
            // Back to the tile as it is.
            self.asked += 1;
            if self.shown.take().is_some() {
                let (n, v) = (self.asked, json!({ "view": self.orig_view, "state": self.orig_state }));
                self.done.lock().unwrap_or_else(|e| e.into_inner()).push(Done::Preview(n, Ok(v)));
                crate::wake::poke();
            }
            self.errors.clear();
            return;
        }
        if !f.problems().is_empty() {
            return;
        }
        self.asked += 1;
        self.running = true;
        let (n, edit) = (self.asked, f.edit_json(&self.id, true).to_string());
        spawn(&self.done, move || Done::Preview(n, os_mcp(&["tile-edit", &edit]).map_err(failure)));
    }

    /// Puts the focus where the sheet was asked to open.
    fn apply_at(&mut self) {
        let Some(at) = self.at.take() else {
            self.focus_moved();
            return;
        };
        let Some(f) = self.form.as_mut() else { return };
        if let Some(day) = at.strip_prefix("day:") {
            f.day = Some((day.to_string(), day_reminders(day)));
            f.focus_on("day.text");
        } else if !f.focus_on(&format!("params.{at}")) {
            f.focus_on(&at);
        }
        self.focus_moved();
    }

    /// The focus moved: a text stop takes the keyboard at the next draw, a key stop gives it to the
    /// surface.
    pub(crate) fn focus_moved(&mut self) {
        let Some(f) = self.form.as_ref() else { return };
        match f.current() {
            Stop::Text(k) => {
                self.root_focus = false;
                self.want = Some(k);
            }
            _ => {
                self.want = Some(String::new());
                self.root_focus = true;
            }
        }
    }

    /// The keyboard should go to the surface now (taken once).
    pub(crate) fn take_root_focus(&mut self) -> bool {
        std::mem::take(&mut self.root_focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The form os-mcp prints for a Sites tile (tileform.rs).
    fn sites() -> Form {
        let v = json!({
            "id": "sites", "title": "Sites", "plate": null, "kit": "sites", "writes_itself": false,
            "fields": [{ "key": "params.links", "name": "links", "section": "content", "kind": "links", "required": true, "value": [
                { "label": "Wikipedia", "url": "https://wikipedia.org" },
                { "label": "OpenStreetMap", "url": "https://openstreetmap.org" }
            ] }],
            "source": null, "spec": null
        });
        Form::from_json(&v, vec!["2x1".into(), "2x2".into()], "2x2".into(), false)
    }

    fn agent_tile() -> Form {
        let v = json!({
            "id": "load", "title": "Load", "plate": "sky", "fields": [],
            "source": { "kind": "command", "text": "uptime", "every": 30, "own": false },
            "spec": "{\n  \"type\": \"Text\"\n}"
        });
        Form::from_json(&v, vec!["2x1".into()], "2x1".into(), false)
    }

    fn texts(f: &Form) -> Vec<String> {
        f.stops().into_iter().map(|s| format!("{s:?}")).collect()
    }

    #[test]
    fn the_walk_goes_content_look_source_advanced_then_done() {
        let f = sites();
        assert_eq!(
            texts(&f),
            [
                "Text(\"params.links.0.label\")",
                "Text(\"params.links.0.url\")",
                "Text(\"params.links.1.label\")",
                "Text(\"params.links.1.url\")",
                "Add(\"params.links\")",
                "Text(\"title\")",
                "Choice(\"size\")",
                "Choice(\"hue\")",
                "Pin",
                "Ask",
                "Done",
            ]
        );
        assert_eq!(f.current(), Stop::Text("params.links.0.label".into()), "Content first");
        let a = agent_tile();
        let s = a.stops();
        let at = |x: &Stop| s.iter().position(|y| y == x).unwrap();
        assert!(at(&Stop::Pin) < at(&Stop::Change) && at(&Stop::Change) < at(&Stop::Text("spec".into())) && at(&Stop::Text("spec".into())) < at(&Stop::Ask));
        assert!(!s.contains(&Stop::Choice("size".into())), "one size: no size row");
    }

    #[test]
    fn tab_walks_and_wraps_and_text_keys_stay_in_the_field() {
        let mut f = sites();
        let n = f.stops().len();
        for _ in 0..n {
            assert!(f.key("tab", false, false, false).moved);
        }
        assert_eq!(f.focus, 0, "wraps to the top");
        f.key("tab", true, false, false);
        assert_eq!(f.current(), Stop::Done, "Shift+Tab from the top: the Done key");
        f.focus = 0;
        let e = f.key("a", false, false, false);
        assert!(!e.taken, "typing is the field's");
        assert!(!f.key("escape", false, false, false).taken, "Esc in a field comes back as its Cancel");
        f.focus_on("title");
        f.key("tab", false, false, false);
        assert_eq!(f.current(), Stop::Choice("size".into()));
        assert!(f.key("escape", false, false, false).close);
    }

    #[test]
    fn sites_rows_are_added_edited_moved_and_removed() {
        let mut f = sites();
        f.focus_on("params.links");
        while f.current() != Stop::Add("params.links".into()) {
            f.key("tab", false, false, false);
        }
        let e = f.key("enter", false, false, false);
        assert!(e.changed);
        assert_eq!(f.current(), Stop::Text("params.links.2.label".into()), "a new row: its label has the keyboard");
        assert!(f.set_text("params.links.2.label", "Archive"));
        assert!(f.set_text("params.links.2.url", "https://archive.org"));
        // Alt+Up moves the row with the focus.
        f.focus_on("params.links.2.url");
        assert!(f.key("up", false, true, false).changed);
        assert_eq!(f.text("params.links.1.label"), "Archive");
        assert_eq!(f.current(), Stop::Text("params.links.1.url".into()));
        // Alt+Backspace removes the first row.
        f.focus_on("params.links.0.label");
        assert!(f.key("backspace", false, true, false).changed);
        let e = f.edit_json("sites", false);
        assert_eq!(
            e,
            json!({ "id": "sites", "params": { "links": [
                { "label": "Archive", "url": "https://archive.org" },
                { "label": "OpenStreetMap", "url": "https://openstreetmap.org" }
            ] } })
        );
        // An empty row added and left is dropped, not refused.
        f.add_row("params.links");
        assert!(f.problems().is_empty());
        assert_eq!(f.edit_json("sites", false), e);
    }

    #[test]
    fn bad_addresses_and_an_empty_title_are_refused_inline() {
        let mut f = sites();
        f.set_text("params.links.0.url", "wikipedia");
        f.set_text("params.links.1.label", "");
        f.set_text("title", "  ");
        let p = f.problems();
        assert_eq!(p.get("params.links.0.url"), Some(&"te_err_url"));
        assert_eq!(p.get("params.links.1.label"), Some(&"te_err_label"));
        assert_eq!(p.get("title"), Some(&"te_err_title"));
        assert!(url_ok("https://a.example/x") && !url_ok("http://a.example") && !url_ok("https://"));
        assert!(repo_ok("octo/hello") && !repo_ok("octo") && !repo_ok("a/b/c"));
        let home = std::env::temp_dir().join(format!("os-shell-picks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for f in ["Pictures/a.jpg", "Pictures/Trips/b.PNG", "Pictures/.hidden/c.jpg", "Pictures/notes.txt"] {
            std::fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
            std::fs::write(home.join(f), b"x").unwrap();
        }
        let mut images = picture_picks(&home, "image");
        images.sort();
        assert_eq!(images, ["~/Pictures/Trips/b.PNG", "~/Pictures/a.jpg"]);
        assert_eq!(picture_picks(&home, "folder"), ["Pictures", "Pictures/Trips"]);
        let _ = std::fs::remove_dir_all(&home);
        assert!(image_ok("~/Pictures/a.JPG") && !image_ok("~/notes.txt") && !image_ok("Pictures/a.jpg") && !image_ok("~/Pictures/../.ssh/a.png"));
    }

    #[test]
    fn ctrl_z_undoes_a_field_at_a_time_and_nothing_changed_is_no_edit() {
        let mut f = sites();
        assert!(!f.has_edit("sites"));
        f.set_text("title", "My");
        f.set_text("title", "My sites");
        f.pick("hue", "sky");
        f.focus_on("hue");
        assert!(f.key("z", false, false, true).changed);
        assert_eq!(f.plate, None);
        assert_eq!(f.title, "My sites", "the hue was one step");
        f.key("z", false, false, true);
        assert_eq!(f.title, "Sites", "the typing in a field is one step");
        assert!(!f.has_edit("sites"));
        assert!(!f.key("z", false, false, true).changed, "nothing left to undo");
    }

    #[test]
    fn one_save_carries_every_change_together() {
        let mut f = sites();
        f.set_text("title", "Reading");
        f.pick("hue", "moss");
        f.set_text("params.links.0.label", "Wiki");
        let e = f.edit_json("sites", false);
        assert_eq!(e["title"], "Reading");
        assert_eq!(e["plate"], "moss");
        assert_eq!(e["params"]["links"][0]["label"], "Wiki");
        assert!(e.get("preview").is_none());
        assert_eq!(f.edit_json("sites", true)["preview"], true);
        // Size and pin are the layout's: never in the tile's version.
        f.pick("size", "2x1");
        assert!(f.edit_json("sites", false).get("size").is_none());
    }

    #[test]
    fn an_agent_command_is_changed_only_after_change_and_says_it_will_ask() {
        let mut f = agent_tile();
        assert!(!f.stops().contains(&Stop::Text("source.text".into())));
        f.focus_on("title");
        while f.current() != Stop::Change {
            f.key("tab", false, false, false);
        }
        assert!(f.key("enter", false, false, false).moved);
        assert_eq!(f.current(), Stop::Text("source.text".into()), "the command field takes the place of CHANGE");
        f.set_text("source.text", "uptime -p");
        // The shell sends a new command; os-mcp saves it untrusted, so the tile asks before it runs.
        assert_eq!(f.edit_json("load", false)["source"], json!({ "command": "uptime -p", "every": 30 }));
    }

    #[test]
    fn records_tick_and_choices_step_with_the_arrows() {
        let v = json!({
            "id": "todo", "title": "Todo", "fields": [
                { "key": "state.items", "name": "items", "kind": "records", "field": "text", "tick": "done", "value": [{ "text": "Milk", "done": false, "ts": 1 }] },
                { "key": "params.mode", "name": "mode", "kind": "choice", "options": ["a", "b"], "value": "a" }
            ]
        });
        let mut f = Form::from_json(&v, vec!["2x2".into()], "2x2".into(), false);
        assert_eq!(f.current(), Stop::Tick("state.items.0".into()));
        assert!(f.key("space", false, false, false).changed);
        f.focus_on("params.mode");
        assert!(f.key("right", false, false, false).changed);
        let e = f.edit_json("todo", false);
        assert_eq!(e["state"]["items"], json!([{ "text": "Milk", "done": true, "ts": 1 }]), "the record keeps its other fields");
        assert_eq!(e["params"]["mode"], "b");
    }
}

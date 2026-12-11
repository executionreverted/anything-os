//! Tiles on the desktop: render_ui, remove_ui, list_ui.
use crate::artifact::{self, all_views, writable_id};
use crate::paths::{expand_home, now_secs};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::spec::{self, Report, TileContext};
use crate::draft::Draft;
use crate::plates::MAX_PLATES;
use crate::{attic, brief, history, lang, layout, probe, provenance, recipes, taste, workspaces};
use serde_json::{json, Value};

/// Bento grid sizes: columns x rows (6-column grid, one row is ~170 px).
pub const SIZES: &[&str] = &["1x1", "2x1", "3x1", "2x2", "1x2", "3x2", "4x2", "6x1", "2x3", "3x3", "4x3"];
pub const MATERIALS: &[&str] = &["glass", "solid", "ceramic"];
const APPEAR: &[&str] = &["print", "grow", "none"];
const UPDATE: &[&str] = &["roll", "flash", "none"];
pub const SALIENCE: &[&str] = &["ambient", "normal", "notable"];

pub const TOOLS: &[Tool] = &[
    Tool { name: "render_ui", describe: describe_render_ui, schema: schema_render_ui, run: render_ui },
    Tool {
        name: "remove_ui",
        describe: || {
            "Removes a tile or deck from the desktop. It goes to the attic (restorable for 7 days), never deleted \
             outright. Removing a deck needs kind:\"deck\". For more than one tile use retire instead of calling this \
             in a loop."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string" },
                    "reason": { "type": "string" },
                    "kind": { "type": "string", "enum": ["tile", "deck"], "description": "required as \"deck\" to remove a deck" }
                }),
                &["id"],
            )
        },
        run: remove_ui,
    },
    Tool {
        name: "list_ui",
        describe: || {
            "Rarely needed: every prompt's [OS context] lists the desktop and every render result ends with its map; \
             called again with nothing changed it only says so. Lists the tiles and decks with their ids, kinds, titles, sizes, materials and age; \
             tiles of an intent workspace are tagged [ws: name]; tiles with interactive elements show their state \
             (what the user ticked, toggled, chose or typed, by element key). It ends with the map of the desktop \
             on screen: where each tile is, at what size, the free cells and the screen's fold."
                .into()
        },
        schema: || {
            object(
                json!({ "workspace": { "type": "string", "description": "only the tiles of this workspace (\"all\": only global tiles)" } }),
                &[],
            )
        },
        run: list_ui,
    },
];

fn describe_render_ui() -> String {
    if workspaces::composer() {
        // Composing a workspace: no render_many, no shell to try URLs with; workspace rules instead. Kits
        // come first, as for the OS agent; the recipes listed are the ones no kit makes.
        return describe_render_ui_full("", &brief::make_order())
            + "\nWORKSPACE: always pass workspace (the workspace you are composing) and ids starting with ws-<workspace>-. \
               Sources: url only (https, public hosts, no ${SECRET} headers); command sources are not available.";
    }
    describe_render_ui_full(brief::DASHBOARD, &brief::make_order())
}

fn describe_render_ui_full(dashboard: &str, make: &str) -> String {
    format!(
        "{}\n{dashboard}\n\nPuts a tile on the OS desktop (a 6-column bento grid; the OS draws the frame and title) when \
         the user asks to see, monitor or use something. A question or a request for ideas gets offer_choices, not \
         tiles. The same id again updates the tile; a new tile showing what a tile of that desktop shows is refused.\n\
         {make}\n\
         SPEC (last): an element tree {{\"type\", \"props\", \"children\"}}; every element also takes \
         key, min, span, grow and menu; no colour props, never a Card at the root.\nComponents (* = required):\n{}tone: {}. \
         Colour (accent orange, warn/bad red) only from a tone, a Gauge, Ring or Progress past warn, a Chart highlight, a Timeline now or \
         a Shape accent: at most one per tile. Every tile is printed on one panel colour: there are no coloured or \
         pastel tiles. The cell is tinted only by state: red when its hero (first Metric, Display, Gauge or Badge) has \
         tone bad or its source fails, orange for warn.\nsize (columns x rows): {}. material: glass (default), ceramic \
         (only today's single most important fact: it ranks the tile first, it is not a fill). plate: the hue of the \
         small square chip in the tile's header (a tag, never a fill), at most 2 per scene. salience \
         ambient|normal|notable.\n\
         LAYOUT: every tile has its own cell on each workspace and the user moves tiles freely (holes stay). A new \
         tile takes the first free hole that fits, or the `cell` you pass; the result ends with the desktop map \
         (each tile's [col, row]). Pass cell only when the user asked for a place; arrange only when they ask for \
         another order or size.\n\
         LIVE DATA: a `source` the OS polls: {{\"url\": \"https://...\", \"every\": 600, \"headers\": {{...}}}} (JSON, \
         every >= 30), {{\"watch\": [\"df\", \"-h\", \"/\"]}} (a read-only argv), {{\"command\": \"shell command printing JSON\", \"every\": 60}} \
         (runs only after the user presses ALLOW on the tile, without API keys or sudo) or {{\"media\": true}}; other \
         output becomes {{\"text\"}}. The render probes it once (SOURCE OK with its keys, or UNBOUND): never curl it \
         first. Bind {{{{path|filter}}}} (dots, [index]); filters: round fixed:N pct take:N tail:N pluck:key last max \
         min sum abs sign upper time day date ago weather weather_icon. Exactly \"{{{{path}}}}\" is the raw value (a \
         List's items). {{{{clock|time}}}}, {{{{clock|day}}}}, {{{{clock|date}}}} are live. Secrets: ${{NAME}} from \
         secrets.env. Prefer keyless APIs.\n\
         NEXT STEPS: `actions`: one row of 1-3 chips; `menu`: up to 6 right-click items. Items: {{\"label\": a short \
         verb, \"icon\"?, one of \"prompt\" (runs through you), \"url\", \"file\", \"copy\", \"refresh\": true, \"run\" \
         (chips) or \"ask\" (menu)}}; destructive: \"danger\": true with \"confirm\".\n\
         DIRECT ACTIONS: a Button or chip with `run` (an argv array, no shell, no bindings) runs in the OS on \
         click. Allowed: {}.\n\
         INTERACTIVE: Checklist, Toggle, Slider, Stepper, Segmented and Input need a key; what the user sets is kept in the \
         tile state ({{{{state.<key>}}}}); on_change:\"agent\" also sends you a line about it.\n\
         APPS: a Button's, Keypad key's or chip's `do` is one operation or a list (at most 12) the OS applies to the \
         tile state without you: {{\"set\": {{\"n\": \"=state.n + 1\"}}}} (a string starting with = is an expression), \
         toggle, clear, append (value), remove (at), submit and load (Form records); and bridges: copy, paste \
         ({{\"paste\": \"clip\"}} puts the clipboard's text in {{{{state.clip}}}} when the key is pressed; the clipboard is \
         never a source), notify, open (https), launch (an app id), focus (a window class), write (a line to a file \
         under ~, asked once), run (an allowed argv), ask (a prompt to you), download (an http(s) link or \
         \"clipboard\", kind audio|video: yt-dlp into ~/Downloads/Media), cancel_download (a job id), scroll (opens \
         an artifact by id) and note (opens a vault note by its path in the note view); with logic, {{\"key\": \"space\"}} \
         hands a key to its key(state, k), as the keyboard does.\n{}\n{}\n\
         The result lists FIXED (applied for you, AutoFix included) and LINT, and ends with LANG. A refusal says \
         what to change; fix it with tile_patch.",
        brief::DESIGN_BRIEF,
        spec::catalog_text(),
        spec::tones().join(", "),
        SIZES.join(", "),
        brief::ACTION_RULES,
        crate::collections::BRIEF,
        brief::PLATFORM,
    )
}

pub(crate) fn schema_render_ui() -> Value {
    object(
        json!({
            "id": { "type": "string", "description": "short, stable id (lowercase, dashes). E.g. server-status" },
            "title": { "type": "string", "description": "short tile label (e.g. Istanbul, Servers)" },
            "size": { "type": "string", "enum": SIZES, "description": "tile size (default 2x1)" },
            "cell": {
                "type": "array",
                "items": { "type": "integer" },
                "description": "optional [col, row] for the tile's top-left corner on the desktop grid (0-based, 6 columns; the map's legend gives each tile's cell); tiles it covers move down. Omit it: a new tile takes the first free hole, an updated one stays where it is"
            },
            "recipe": { "type": "string", "description": "instead of spec (MAKE)" },
            "fields": { "type": "object", "description": "recipe fields: paths into the source's JSON, or values when there is no source" },
            "spec": { "type": "object", "description": "element tree (when no recipe fits)" },
            "detail": {
                "type": "object",
                "description": "optional focus view when the user opens the tile (same components and bindings): the full list, more metrics, sources. Omit it when the tile shows everything."
            },
            "material": { "type": "string", "enum": MATERIALS },
            "plate": { "type": "string", "enum": plate_names(), "description": "the hue of the square chip in the tile's header (a tag, not a fill: every tile shares one panel colour); none clears it; at most 2 plated tiles per desktop or workspace" },
            "motion": {
                "type": "object",
                "properties": { "appear": { "type": "string", "enum": APPEAR }, "update": { "type": "string", "enum": UPDATE } }
            },
            "salience": { "type": "string", "enum": SALIENCE },
            "actions": {
                "type": "array",
                "description": "optional row of 1-3 next-step chips at the tile's foot: [{label, icon?, prompt|url|file|copy|refresh|run, danger?, confirm?}]",
                "items": { "type": "object" }
            },
            "menu": {
                "type": "array",
                "description": "optional right-click items for the tile (at most 6): [{label, icon?, prompt|url|file|copy|refresh|ask, danger?, confirm?}]",
                "items": { "type": "object" }
            },
            "source": {
                "type": "object",
                "description": "optional live data source polled by the OS: {url, every, headers}, {command, every}, {media: true, player}, {collection, where, sort, limit}, {watch: \"~/file-or-folder\" | [read-only argv], every}, {notes: \"recent\" | \"daily\" | \"graph\"} (the user's notes vault: the newest notes, today's daily note, the link graph) or {calendar: \"upcoming\", days} (the user's calendar events and reminders ahead)",
                "properties": {
                    "watch": { "description": "a file or folder under ~ (read again the moment it changes) or a read-only argv such as [\"df\", \"-h\", \"/\"]" },
                    "url": { "type": "string" },
                    "command": { "type": "string" },
                    "media": { "type": "boolean", "description": "true: what an MPRIS player is playing (see MEDIA in the description)" },
                    "player": { "type": "string", "description": "with media: the player to follow, e.g. spotify (default: the first player)" },
                    "every": { "type": "integer", "description": "seconds between refreshes: url 30-86400 (default 600), command 1-86400 (default 600), media 1-86400 (default 1)" },
                    "headers": { "type": "object" },
                    "bloom": { "type": "boolean", "description": "true for an event feed (new issues, messages, reminders): the tile glows softly once each time new data replaces old; leave it out for meters that change all the time" },
                    "notes": { "type": "string", "enum": ["recent", "daily", "graph"], "description": "the notes vault: recent {count, notes: [{title, rel, modified, hay}]}, daily {rel, text, open, done}, graph {nodes, lines, at: {\"x,y\": rel}} on cols x rows" },
                    "collection": { "type": "string", "description": "a collection (see COLLECTIONS): its records, count, total and sums; with where, sort, limit" },
                    "calendar": { "type": "string", "enum": ["upcoming"], "description": "the user's calendars and reminders: {items: [{at, end, text, all_day, kind: event|reminder}]} for the next days (default 14), soonest first; bind an Agenda to {{items}}" },
                    "days": { "type": "integer", "description": "with calendar: how many days ahead, 1-60" },
                    "where": { "type": "string" },
                    "sort": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            },
            "data_file": { "type": "string", "description": "the file the user named that the tile's numbers come from" },
            "workspace": {
                "type": "string",
                "description": "intent workspace the tile belongs to; default: the global desktop, or the workspace on screen when it hides global tiles"
            },
            "replace_kind": { "type": "boolean", "description": "true to replace a deck with this tile" },
            "state": {
                "type": "object",
                "description": "values by element key; overrides what the user set (omit to keep them)"
            },
            "views": {
                "type": "object",
                "description": "always give the tile's other three layouts (FOUR SIZES: S 1x1, M 2x1, L 2x2, XL 4x2; spec is the one at size): {\"1x1\": spec, \"2x1\": spec, \"4x2\": spec}; same state, source and logic; each larger layout shows more information, never the same one scaled"
            },
            "every": {
                "type": "object",
                "description": "ticks while the tile is open or focused: {ms (>= 67), do: state operations, while: \"=expr\"}"
            },
            "autoplay": {
                "type": "boolean",
                "description": "with every: the tile ticks by itself whenever it is on screen (an ambient simulation, a clock face), not only while open or focused; leave it out for games that wait for keys. The user can turn it off in the tile's menu"
            },
            "user_text": {
                "description": "the state key (or keys) where the user writes free text on this tile (a note or journal field): the heartbeat reads new lines there",
                "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }]
            },
            "acts": {
                "type": "object",
                "description": "the tile's actions for tile_act, so you can change its state later as its keys do: {name: {about, list: \"tasks\", op: add|toggle|remove|clear_done, field?, check?} | {about, args: {name: text|number|bool}, do: state ops reading data.args.<name>} | {about, key: one of keys (logic)}}"
            },
            "keys": {
                "description": "keys while the tile is open or focused: {\"left\": ops, \"space\": true (to logic)} or [names] (to logic); up down left right space enter backspace tab a-z 0-9"
            },
            "logic": {
                "type": "string",
                "description": "Luau source: function tick(state, dt) / function key(state, k) returning the new state (sandboxed, no IO)"
            }
        }),
        &["id", "title"],
    )
}

/// A usable id from what the agent wrote ("Server Status" -> server-status), with a FIXED line when it
/// had to change.
pub(crate) fn normalize_id(raw: &str) -> (String, Option<String>) {
    let mut id = String::new();
    for c in raw.trim().chars().flat_map(char::to_lowercase) {
        let c = match c {
            'ı' => 'i',
            'ş' => 's',
            'ğ' => 'g',
            'ü' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            '\u{307}' => continue,
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id: String = id.chars().take(64).collect::<String>().trim_end_matches('-').to_string();
    let note = (id != raw && !id.is_empty()).then(|| format!("id \"{raw}\" -> {id}"));
    (id, note)
}

/// The plate ring (os-ui plates.rs): a tile may own one hue; "none" clears it. Red is never a plate.
fn plate_names() -> Vec<&'static str> {
    std::iter::once("none").chain(crate::plates::PLATES).collect()
}

fn check_enum(args: &Value, key: &str, allowed: &[&str]) -> Result<Option<String>, String> {
    match opt(args, key) {
        None => Ok(None),
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(Some(s.clone())),
        Some(v) => Err(format!("{key}: {v} is not one of {}", allowed.join(", "))),
    }
}

/// Refresh interval in seconds, as the shell applies it (os-shell datasrc.rs): urls 30..86400
/// (default 600), media 1.. (1), a file 5.. (30), the window list 2.. (5), a command 1.. (600); never
/// above 86400.
pub fn source_every(src: &Value) -> u64 {
    let (min, default) = if src.get("url").is_some() {
        (30, 600)
    } else if src.get("media").is_some() {
        (1, 1)
    } else if src.get("file").is_some() {
        (5, 30)
    } else if src.get("windows").is_some() {
        (2, 5)
    } else if src.get("notes").is_some() {
        (5, if src["notes"] == "daily" { 5 } else { 60 })
    } else if src.get("calendar").is_some() {
        // Files on this machine; a sync changes them at most every few minutes.
        (30, 300)
    } else if src.get("watch").is_some_and(Value::is_string) {
        (60, 600)
    } else if src.get("watch").is_some_and(|w| w.get(0).is_some_and(|p| p == "gh")) {
        (spec::action::GH_MIN_EVERY, 300)
    } else if src.get("watch").is_some() {
        (2, 10)
    } else {
        (1, 600)
    };
    src["every"].as_u64().unwrap_or(default).clamp(min, 86_400)
}

/// The kinds of source, exactly one per source.
const SOURCE_KINDS: [&str; 9] = ["url", "command", "media", "file", "windows", "collection", "watch", "notes", "calendar"];

/// Why the clipboard is not a source, and what to do instead.
const NO_CLIPBOARD_SOURCE: &str = "source: the OS never polls the clipboard (a copied password would show on the desktop). \
    Read it when the user presses a key instead: a Button {\"label\": \"Paste\", \"do\": {\"paste\": \"clip\"}} puts its \
    text in {{state.clip}}";

/// A command that reads the clipboard or its history (polled, it would show whatever is copied).
fn reads_clipboard(cmd: &str) -> bool {
    ["wl-paste", "xclip", "xsel", "cliphist", "copyq", "clipman", "os-ctl clip", "state/os/clipboard"].iter().any(|r| cmd.contains(r))
}

/// A source is exactly one of: url (http/https), command (a shell command printing JSON), media (true;
/// optional player), file (a file under ~) or windows (true). Returns lint lines for values the shell
/// will adjust.
fn check_source(src: &Value) -> Result<Vec<String>, String> {
    if src.get("clipboard").is_some_and(|v| !v.is_null()) || src.get("command").and_then(Value::as_str).is_some_and(reads_clipboard) {
        return Err(NO_CLIPBOARD_SOURCE.into());
    }
    let kinds: Vec<&str> = SOURCE_KINDS.into_iter().filter(|k| src.get(*k).is_some_and(|v| !v.is_null())).collect();
    let one = || format!("source needs exactly one of: {}", SOURCE_KINDS.join(", "));
    let [kind] = kinds.as_slice() else { return Err(one()) };
    if *kind == "collection" {
        return crate::collections::check_source(src);
    }
    let url = src.get("url").and_then(Value::as_str);
    let cmd = src.get("command").and_then(Value::as_str);
    let media = src.get("media").filter(|v| !v.is_null());
    match *kind {
        "file" => {
            let f = src["file"].as_str().unwrap_or("");
            spec::ops::home_file(f).map_err(|e| format!("source.file: {e}"))?;
        }
        "windows" if src[*kind] != Value::Bool(true) => return Err("source.windows: true".into()),
        "notes" if !["recent", "daily", "graph"].contains(&src["notes"].as_str().unwrap_or("")) => return Err("source.notes: recent, daily or graph".into()),
        "calendar" if src["calendar"] != "upcoming" => return Err("source.calendar: \"upcoming\"".into()),
        "calendar" if src.get("days").is_some_and(|d| d.as_u64().is_none_or(|d| !(1..=60).contains(&d))) => return Err("source.days: 1 to 60".into()),
        "watch" => match &src["watch"] {
            Value::String(p) => {
                spec::ops::home_file(p.trim_end_matches('/')).map_err(|e| format!("source.watch: {e}"))?;
            }
            Value::Array(a) => {
                let argv: Vec<String> = a.iter().map(|x| x.as_str().map(str::to_string).ok_or("source.watch: an argv of strings")).collect::<Result<_, _>>()?;
                spec::action::check_read(&argv).map_err(|e| format!("source.{e}"))?;
            }
            _ => return Err("source.watch: a file or folder under ~ (\"~/notes/todo.md\", \"~/Downloads\") or a read-only argv ([\"df\", \"-h\", \"/\"])".into()),
        },
        _ => {}
    }
    match (url, cmd, media) {
        _ if ["file", "windows", "watch", "notes", "calendar"].contains(kind) => {}
        (Some(u), None, None) if u.starts_with("https://") || u.starts_with("http://") => {}
        (None, Some(c), None) if !c.trim().is_empty() => {}
        (None, None, Some(Value::Bool(true))) => {
            if let Some(p) = src.get("player").filter(|v| !v.is_null()) {
                let ok = p.as_str().is_some_and(|p| {
                    !p.is_empty() && p.len() <= 64 && !p.starts_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-,%".contains(c))
                });
                if !ok {
                    return Err(format!("source.player: {p} is not a player name (e.g. \"spotify\")"));
                }
            }
        }
        _ => return Err(one()),
    }
    let mut lints = Vec::new();
    if cmd.is_some_and(|c| spec::action::read_command(c).is_none() && (cfg!(test) || !crate::paths::approved_commands().iter().any(|a| a == c))) {
        lints.push(
            "SOURCE COMMAND WAITS FOR THE USER: the tile shows the command and an ALLOW key, and runs it only after the user presses it              (without API keys, no sudo). Prefer a read-only watch argv ([\"df\", \"-h\", \"/\"]), which runs at once, or a url"
                .into(),
        );
    }
    match src.get("every").filter(|v| !v.is_null()) {
        None => {}
        Some(e) if e.as_u64().is_none() => return Err(format!("source.every: whole seconds, got {e}")),
        Some(e) => {
            let (asked, used) = (e.as_u64().unwrap_or(0), source_every(src));
            if asked != used {
                lints.push(format!("SOURCE EVERY {asked} s becomes {used} s (urls and the calendar 30-86400, a file 5-, windows and a watched command 2-, command and media 1-86400)"));
            }
        }
    }
    Ok(lints)
}

fn check_motion(m: &Value) -> Result<(), String> {
    for (k, allowed) in [("appear", APPEAR), ("update", UPDATE)] {
        if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
            if !v.as_str().map_or(false, |s| allowed.contains(&s)) {
                return Err(format!("motion.{k}: {v} is not one of {}", allowed.join(", ")));
            }
        }
    }
    Ok(())
}

/// Desktop-wide: more than one ceramic tile per six tiles.
fn ceramic_lint(id: &str, material: Option<&str>) -> Option<String> {
    let others = all_views().into_iter().filter(|(other, _)| other != id).collect::<Vec<_>>();
    let ceramic = others.iter().filter(|(_, v)| v["material"].as_str() == Some("ceramic")).count()
        + usize::from(material == Some("ceramic"));
    let max = ((others.len() + 1) / 6).max(1);
    (ceramic > max).then(|| format!("CERAMIC {ceramic} on the desktop (max {max} for {} tiles)", others.len() + 1))
}

/// One scene (the global desktop or a workspace): more than two plated tiles.
fn plate_lint(id: &str, plate: Option<&str>, workspace: Option<&str>) -> Option<String> {
    plate?;
    let plated = all_views()
        .into_iter()
        .filter(|(other, v)| other != id && workspaces::scope(other, v).as_deref() == workspace && v["plate"].as_str().is_some_and(|p| p != "none"))
        .count()
        + 1;
    (plated > MAX_PLATES).then(|| format!("PLATES {plated} in this scene (max {MAX_PLATES}): keep the plate for the tile that matters most"))
}

/// A validated tile that is ready to write; render_ui and render_many share this path.
pub(crate) struct Prepared {
    pub(crate) id: String,
    view: Value,
    /// The tile state to write next to view.json (None: no interactive elements, nothing to keep).
    state: Option<Value>,
    /// What render_ui applied for the agent (a recipe, repairs, a smaller size), one line each.
    fixed: Vec<String>,
    lints: Vec<String>,
    /// The collection a kit makes or widens for this tile ({name, fields}): written with the tile, after
    /// every check passed.
    pub(crate) collection: Option<Value>,
    /// The cell the agent asked for ([col, row]), placed after the tile is written.
    cell: Option<(u32, u32)>,
}

pub(crate) fn prepare(args: &Value) -> Result<Prepared, String> {
    // AutoFix (autofix.rs) repairs what has one obvious fix before anything is checked.
    let mut autofixes = crate::autofix::Fixes::default();
    let mut owned = args.clone();
    crate::autofix::args(&mut owned, &mut autofixes);
    let args = &owned;
    let (id, id_fixed) = normalize_id(arg(args, "id"));
    let id = id.as_str();
    if !artifact::slug_ok(id) {
        return Err(format!(
            "id must contain only lowercase letters, digits and dashes (e.g. server-status); received {}",
            artifact::received_id(args)
        ));
    }
    writable_id(id)?;
    let (workspace, ws_note) = workspaces::check_render(id, args)?;
    if artifact::kind(id).as_deref() == Some("deck") && opt(args, "replace_kind").and_then(Value::as_bool) != Some(true) {
        let n = artifact::read_deck(id).map_or(0, |d| d["slides"].as_array().map_or(0, Vec::len));
        return Err(format!("\"{id}\" is a deck with {n} slides. Pick another id, or pass replace_kind:true to replace the deck."));
    }
    let mut fixed: Vec<String> = id_fixed.into_iter().chain(ws_note).collect();
    let recipe = match arg(args, "recipe") {
        "" => None,
        name => Some(recipes::find(name)?),
    };
    let source = opt(args, "source").cloned().or_else(|| {
        let default = recipe.and_then(|r| r.default_source(args));
        // A recipe's own source (system: the OS's cpu/memory/disk command) runs without asking.
        if let Some(cmd) = default.as_ref().and_then(|d| d["command"].as_str()) {
            crate::paths::trust_kit_command(cmd);
        }
        default
    });
    let source_lints = match &source {
        Some(src) => check_source(src)?,
        None => Vec::new(),
    };
    // The source is tried once: a recipe maps its fields to the data, and every binding is checked.
    let probed = source.as_ref().and_then(probe::fetch);
    let data = probed.as_ref().and_then(|p| p.as_ref().ok());
    let mut size = match arg(args, "size") {
        s if SIZES.contains(&s) => s.to_string(),
        _ => "2x1".to_string(),
    };
    // Nothing playing is not a hero: a media tile stays one row until a player runs.
    if source.as_ref().is_some_and(|s| s["media"] == true) && size != "2x1" && !probe::player_running() {
        fixed.push(format!("size {size} -> 2x1: no music player is running, so the tile stays small"));
        size = "2x1".to_string();
    }
    let mut spec = match (recipe, opt(args, "spec")) {
        (Some(_), Some(_)) => return Err("pass recipe (with fields) or spec, not both".into()),
        (Some(r), None) => {
            let e = recipes::expand(r, args, source.is_some(), data)?;
            size = e.size;
            let notes = if e.notes.is_empty() { String::new() } else { format!(": {}", e.notes.join("; ")) };
            fixed.insert(0, format!("recipe {} {size}{notes}", r.name));
            e.spec
        }
        (None, Some(spec)) => spec.clone(),
        (None, None) => return Err("give spec (an element tree) or recipe with its fields".into()),
    };
    let mut detail = opt(args, "detail").cloned();
    let mut menu = opt(args, "menu").cloned();
    let mut actions = opt(args, "actions").cloned();
    let mut title = Value::String(args.get("title").and_then(Value::as_str).unwrap_or(id).to_string());
    let emoji = spec::strip_emoji(&mut spec)
        + detail.as_mut().map_or(0, spec::strip_emoji)
        + menu.as_mut().map_or(0, spec::strip_emoji)
        + actions.as_mut().map_or(0, spec::strip_emoji)
        + spec::strip_emoji(&mut title);

    crate::autofix::tree(&mut spec, "spec", &mut autofixes);
    if let Some(d) = detail.as_mut() {
        crate::autofix::tree(d, "detail", &mut autofixes);
    }
    fixed.extend(autofixes.line());
    taste::repair(&mut spec, "spec", &mut fixed);
    // No size given: a spec tile is as big as its content needs.
    if arg(args, "size").is_empty() && recipe.is_none() {
        let best = taste::best_size(&spec);
        if best != size {
            fixed.push(format!("size {best}: what the content needs (no size was given)"));
            size = best.to_string();
        }
    }
    if let Some(d) = detail.as_mut() {
        taste::repair(d, "detail", &mut fixed);
    }
    // The chips row takes its share of the tile's body, so the tile is judged with it.
    let verdict = match &actions {
        Some(items) => {
            let with_row = json!({ "type": "Stack", "props": { "gap": 16 }, "children": [spec, { "type": "Actions", "props": { "items": items } }] });
            taste::judge(&with_row, "spec", &size, true)
        }
        None => taste::judge(&spec, "spec", &size, true),
    };
    let detail_verdict = detail.as_ref().map(|d| taste::judge(d, "detail", &size, false));
    let report = Report::check(&spec, "spec");
    let detail_report = detail.as_ref().map(|d| Report::check(d, "detail"));
    let mut errors = report.errors.clone();
    let trees: Vec<&Value> = std::iter::once(&spec).chain(detail.as_ref()).collect();
    let (collection_errors, collection_lints) = crate::collections::check_tile(&trees, source.as_ref());
    errors.extend(collection_errors);
    errors.extend(detail_report.iter().flat_map(|r| r.errors.clone()));
    errors.extend(decoration(&spec, title.as_str().unwrap_or(id), source.is_some() || opt(args, "actions").is_some()));
    if let Some(now) = spec::Clock::now() {
        errors.extend(spec::static_times(&report, now));
        errors.extend(detail_report.iter().flat_map(|r| spec::static_times(r, now)));
    }
    if let Some(m) = &menu {
        spec::validate_items(m, "menu", spec::Items::Menu, &mut errors);
    }
    if let Some(a) = &actions {
        spec::validate_items(a, "actions", spec::Items::Chips, &mut errors);
        if report.actions > 0 {
            errors.push("actions: the spec has an Actions row too; a tile has one row of next steps, keep it in actions".into());
        }
    }
    errors.extend(verdict.errors);
    errors.extend(detail_verdict.iter().flat_map(|v| v.errors.clone()));
    if !errors.is_empty() {
        return Err(format!("Invalid tile, fix it and try again:\n{}", errors.join("\n")));
    }
    fixed.extend(verdict.fixed);
    let size = verdict.size;
    // A recipe tile is designed again for its smaller sizes, so it shows well when the user makes it smaller.
    let variants = recipe.map(|r| recipe_variants(r, args, source.is_some(), data, &size)).filter(|v| !v.is_empty());
    let material = check_enum(args, "material", MATERIALS)?;
    let plate = check_enum(args, "plate", &plate_names())?.filter(|p| p != "none");
    let salience = check_enum(args, "salience", SALIENCE)?;
    let motion = opt(args, "motion").cloned();
    if let Some(m) = &motion {
        check_motion(m)?;
    }
    let data_file = match arg(args, "data_file") {
        "" => None,
        f if expand_home(f).is_file() => Some(f.to_string()),
        f => return Err(format!("data_file {f} does not exist")),
    };
    let state = tile_state(id, &spec, detail.as_ref(), opt(args, "state"))?;
    let program_lints = check_program(args, state.as_ref())?;
    let (views, view_lints) = check_views(args, &size, &mut fixed)?;
    fn user_text(args: &Value) -> Option<Value> {
        let ok = |k: &str| !k.is_empty() && k.len() <= 32 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        let keys: Vec<&str> = match opt(args, "user_text")? {
            Value::String(k) => vec![k.as_str()],
            Value::Array(ks) => ks.iter().filter_map(Value::as_str).collect(),
            _ => return None,
        };
        let keys: Vec<&str> = keys.into_iter().filter(|k| ok(k)).take(4).collect();
        (!keys.is_empty()).then(|| json!(keys))
    }
    let acts = match opt(args, "acts").filter(|a| !a.is_null()) {
        Some(a) => {
            let keys: Vec<String> = spec::program::parse(args).map(|p| p.keys.iter().map(|(k, _)| k.to_string()).collect()).unwrap_or_default();
            Some(crate::tileact::check(a, &keys).map_err(|e| format!("Invalid tile, fix it and try again:
{e}"))?)
        }
        None => None,
    };

    let title_text = title.as_str().unwrap_or(id).to_string();
    let source_every = source.as_ref().map(source_every);
    let cx = TileContext { title: &title_text, size: &size, material: material.as_deref(), source_every, data_file: data_file.is_some() };
    let mut lints = spec::lint_tile(&report, &cx);
    lints.extend(verdict.lints);
    lints.extend(detail_verdict.into_iter().flat_map(|v| v.lints));
    lints.extend(source_lints);
    lints.extend(program_lints);
    lints.extend(view_lints);
    lints.extend(collection_lints);
    lints.extend(detail_report.iter().flat_map(|r| r.lints.clone()));
    let trees: Vec<&Value> = std::iter::once(&spec).chain(detail.as_ref()).collect();
    lints.extend(probe::lint(&probed, &trees));
    lints.extend(ceramic_lint(id, material.as_deref()));
    lints.extend(plate_lint(id, plate.as_deref(), workspace.as_deref()));
    if emoji > 0 {
        lints.push(format!("EMOJI {emoji} stripped"));
    }

    let mut view = json!({ "id": id, "kind": "tile", "title": title_text, "size": size, "spec": spec, "updated": now_secs() });
    for (key, value) in [
        ("detail", detail),
        ("menu", menu),
        ("actions", actions),
        ("source", source),
        ("motion", motion),
        ("material", material.map(Value::String)),
        ("plate", plate.map(Value::String)),
        ("salience", salience.map(Value::String)),
        ("data_file", data_file.map(Value::String)),
        ("workspace", workspace.map(Value::String)),
        ("recipe", recipe.map(|r| Value::String(r.name.to_string()))),
        ("variants", variants.map(Value::Object)),
        ("views", views.map(Value::Object)),
        ("every", opt(args, "every").cloned()),
        ("acts", acts),
        ("user_text", user_text(args)),
        ("autoplay", opt(args, "autoplay").filter(|v| v.is_boolean()).cloned()),
        ("keys", opt(args, "keys").cloned()),
        ("logic", opt(args, "logic").cloned()),
    ] {
        if let Some(v) = value {
            view[key] = v;
        }
    }
    let old = artifact::read_view(id);
    if old.is_none() {
        if let Some(refusal) = duplicate(id, &view) {
            return Err(refusal);
        }
        lints.extend(shown_elsewhere(id, &view));
    }
    provenance::stamp(&mut view, old.as_ref());
    let via = recipe.map_or("spec".to_string(), |r| format!("recipe {}", r.name));
    provenance::gen(&mut view, &via);
    let cell = opt(args, "cell").map(layout::parse_cell).transpose()?;
    Ok(Prepared { id: id.to_string(), view, state, fixed, lints, collection: None, cell })
}

/// A tile's views: the same tile designed for other sizes (`{"1x1": spec, "4x2": spec}`), sharing its
/// state, source and logic. The shell draws the view for the size the tile has, or the nearest smaller
/// one. Each is checked like the spec, and judged at its own size: it must fill it (the density rule)
/// without being cut. Returns the checked views and lint lines.
pub(crate) fn check_views(args: &Value, size: &str, fixed: &mut Vec<String>) -> Result<(Option<serde_json::Map<String, Value>>, Vec<String>), String> {
    let Some(given) = opt(args, "views") else { return Ok((None, Vec::new())) };
    let refuse = |e: Vec<String>| format!("Invalid tile, fix it and try again:\n{}", e.join("\n"));
    let given = given.as_object().ok_or_else(|| refuse(vec!["views: an object of size -> spec, {\"1x1\": {...}, \"4x2\": {...}}".into()]))?;
    let (mut views, mut errors, mut lints) = (serde_json::Map::new(), Vec::new(), Vec::new());
    for (at, spec) in given {
        let path = format!("views.{at}");
        if !SIZES.contains(&at.as_str()) {
            errors.push(format!("{path}: not a tile size ({})", SIZES.join(", ")));
            continue;
        }
        if at == size {
            errors.push(format!("{path}: {size} is the tile's own size, so its view is `spec`"));
            continue;
        }
        let mut spec = spec.clone();
        spec::strip_emoji(&mut spec);
        let mut autofixes = crate::autofix::Fixes::default();
        crate::autofix::tree(&mut spec, &path, &mut autofixes);
        fixed.extend(autofixes.line());
        taste::repair(&mut spec, &path, fixed);
        let report = Report::check(&spec, &path);
        errors.extend(report.errors);
        let verdict = taste::judge(&spec, &path, at, true);
        errors.extend(verdict.errors);
        lints.extend(verdict.lints);
        if verdict.size != *at {
            lints.push(format!("SIZE {path} would fit a {}: give the {at} view more (a chart, a list, a hero value)", verdict.size));
        }
        views.insert(at.clone(), spec);
    }
    if !errors.is_empty() {
        return Err(refuse(errors));
    }
    Ok((Some(views).filter(|v| !v.is_empty()), lints))
}

/// A tile's program (`every`, `keys`, `logic`; os-genui program.rs): it parses, its logic loads and runs
/// once (tick, then every bound key) within the limits on the tile's first state, and every part has
/// something to run. Returns lint lines.
fn check_program(args: &Value, state: Option<&Value>) -> Result<Vec<String>, String> {
    let refuse = |e: String| format!("Invalid tile, fix it and try again:
{e}");
    let p = spec::program::parse(args).map_err(refuse)?;
    let mut lints = Vec::new();
    let keys: Vec<&str> = p.keys.iter().map(|(k, _)| k.as_str()).collect();
    let checked = match &p.logic {
        Some(src) => Some(os_logic::check(src, state.unwrap_or(&Value::Null), &keys).map_err(refuse)?),
        None => None,
    };
    let (tick, key) = checked.as_ref().map_or((false, false), |c| (c.tick, c.key));
    if let Some(e) = &p.every {
        if e.ops.is_empty() && !tick {
            return Err(refuse("every: give it `do` operations, or logic with function tick(state, dt)".into()));
        }
        let asked = opt(args, "every").and_then(|e| e["ms"].as_f64()).unwrap_or(0.0);
        if asked < spec::program::TICK_MIN_MS as f64 {
            lints.push(format!("EVERY {asked} ms becomes {} ms (at most 15 ticks a second)", spec::program::TICK_MIN_MS));
        }
    } else if tick {
        lints.push("LOGIC tick() never runs: add every {\"ms\": 150}".into());
    }
    if p.keys.iter().any(|(_, ops)| ops.is_empty()) && !key {
        return Err(refuse("keys: a key sent to logic (true, or in a list) needs function key(state, k)".into()));
    }
    Ok(lints)
}

/// What a tile shows, so that a second tile of the same thing can be refused: its recipe, or for a tile
/// written before recipes were recorded, the clock, system and media recipes recognised by their output.
fn purpose(view: &Value) -> Option<String> {
    if let Some(r) = view["recipe"].as_str() {
        return Some(r.to_string());
    }
    let clock = view["spec"].to_string().contains(r#""value":"{{clock|time}}""#);
    match view.get("source").filter(|s| s.is_object()) {
        // The clock kit reads the calendar for what comes next beside the time.
        None if clock => Some("clock".into()),
        Some(s) if clock && s["calendar"].is_string() => Some("clock".into()),
        Some(s) if s["command"].as_str() == Some(recipes::SYSTEM_COMMAND) => Some("system".into()),
        Some(s) if s["media"].as_bool() == Some(true) => Some("media".into()),
        _ => None,
    }
}

/// Two tiles show the same thing: the same purpose fed by the same source (refresh rate aside); without a
/// source the content is the spec, except for a recipe without fields (the clock).
fn same_subject(a: &Value, b: &Value) -> bool {
    let source = |v: &Value| {
        let mut s = v.get("source").cloned().unwrap_or(Value::Null);
        if let Some(o) = s.as_object_mut() {
            o.remove("every");
        }
        s
    };
    let Some(what) = purpose(a).filter(|p| purpose(b).as_ref() == Some(p)) else { return false };
    let fieldless = recipes::find(&what).map_or(false, |r| r.fieldless());
    source(a) == source(b) && (!source(a).is_null() || fieldless || a["spec"] == b["spec"])
}

/// The refusal for a new tile that shows what a tile on the same desktop already shows, naming that tile.
fn duplicate(id: &str, view: &Value) -> Option<String> {
    let what = purpose(view)?;
    let scope = workspaces::scope(id, view);
    let (other, v) = all_views().into_iter().find(|(o, v)| o != id && workspaces::scope(o, v) == scope && same_subject(view, v))?;
    Some(format!(
        "\"{other}\" ({}) already shows the {what} on this desktop. Update it with render_ui id \"{other}\" instead of \
         adding a second tile.",
        v["title"].as_str().unwrap_or(&other)
    ))
}

/// A new tile that shows what a tile of another desktop (a workspace, or the global one) already shows: a
/// note, not a refusal, since that desktop may be out of sight here.
fn shown_elsewhere(id: &str, view: &Value) -> Option<String> {
    let scope = workspaces::scope(id, view);
    let (other, v) = all_views().into_iter().find(|(o, v)| o != id && workspaces::scope(o, v) != scope && same_subject(view, v))?;
    let place = workspaces::scope(&other, &v).map_or("the global desktop".to_string(), |w| format!("workspace {w}"));
    Some(format!("ALSO SHOWN \"{other}\" shows the same on {place}; fine only if the user wants it on both"))
}

/// Decoration posing as content: a Display that spells the tile's title ("ARAÇ" on "Araçlar"), or a tile
/// with no data and nothing to do: only ornaments (Pattern, Glyph, Shape, Icon, Divider) and labels
/// (Heading, Badge, a Display of a word), no source, no binding and no key, field or Timer.
fn decoration(spec: &Value, title: &str, has_data: bool) -> Vec<String> {
    fn walk(el: &Value, at: &str, title: &str, errors: &mut Vec<String>, content: &mut bool) {
        let ty = el["type"].as_str().unwrap_or("");
        let word = el["props"]["value"].as_str().filter(|v| ty == "Display" && !v.contains("{{"));
        if let Some(v) = word {
            let (word, name) = (normalize_id(v).0, normalize_id(title).0);
            if word.len() >= 3 && !word.chars().any(|c| c.is_ascii_digit()) && (name.starts_with(&word) || word.starts_with(&name)) {
                errors.push(format!("{at}: a Display that spells the title (\"{v}\") is decoration; the OS already draws the title. Give the hero real data, or no hero (a small tile needs none)"));
            }
        }
        let label = matches!(ty, "Heading" | "Badge") || word.is_some_and(|v| !v.chars().any(|c| c.is_ascii_digit()));
        let ornament = label || matches!(ty, "Pattern" | "Glyph" | "Shape" | "Icon" | "Divider" | "Skeleton" | "Stack" | "Grid" | "Card" | "");
        *content |= !ornament;
        for (i, c) in el["children"].as_array().into_iter().flatten().enumerate() {
            walk(c, &format!("{at}.children[{i}]"), title, errors, content);
        }
    }
    let mut errors = Vec::new();
    let mut content = false;
    walk(spec, "spec", title, &mut errors, &mut content);
    if !content && !has_data && !spec.to_string().contains("{{") {
        errors.push(
            "spec: no data and nothing to do (only ornaments and labels: Pattern, Glyph, Shape, Icon, Heading, Badge, a Display of a word). \
             A tile shows data (a source, {{bindings}}, real rows) or is a tool the user acts in: a Form, Keypad, Timer, Checklist, Input, \
             or keys with do/run (APPS in the render_ui description). Decoration alone is not a tile"
                .into(),
        );
    }
    errors
}

/// render_many: two new tiles of one call that show the same thing on the same desktop.
pub(crate) fn batch_duplicates(tiles: &[Prepared]) -> Vec<String> {
    let mut out = Vec::new();
    for (j, b) in tiles.iter().enumerate() {
        let scope = workspaces::scope(&b.id, &b.view);
        if let Some(i) = tiles[..j].iter().position(|a| same_subject(&a.view, &b.view) && workspaces::scope(&a.id, &a.view) == scope) {
            out.push(format!("tiles[{j}]: shows the same as tiles[{i}] (\"{}\"); keep one", tiles[i].id));
        }
    }
    out
}

/// The state a tile keeps: what the user already set wins over the elements' defaults, and an explicit
/// `state` argument wins over both (that is how the agent changes a value the user set).
fn tile_state(id: &str, spec: &Value, detail: Option<&Value>, given: Option<&Value>) -> Result<Option<Value>, String> {
    let mut state = serde_json::Map::new();
    spec::state_defaults(spec, &mut state);
    if let Some(d) = detail {
        spec::state_defaults(d, &mut state);
    }
    if let Some(Value::Object(kept)) = artifact::read_state(id) {
        state.extend(kept);
    }
    match given {
        None | Some(Value::Null) => {}
        Some(Value::Object(g)) => state.extend(g.clone()),
        Some(other) => return Err(format!("state: an object of element keys and values, got {other}")),
    }
    Ok((!state.is_empty()).then_some(Value::Object(state)))
}

impl Prepared {
    /// One line for render_many: the tile, its size, then what was fixed and what to look at.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!("- {} {}", self.id, self.view["size"].as_str().unwrap_or("2x1"));
        if let Some(w) = self.view["workspace"].as_str() {
            line.push_str(&format!(" [ws: {w}]"));
        }
        for f in &self.fixed {
            line.push_str(&format!("\n  FIXED: {f}"));
        }
        for l in &self.lints {
            line.push_str(&format!("\n  LINT: {l}"));
        }
        line
    }

    pub(crate) fn view(&self) -> &Value {
        &self.view
    }

    /// A tile made by a kit: the view keeps the kit and its params (tile_patch re-expands it, tile_recall
    /// offers it again); what the kit adjusted is reported first.
    pub(crate) fn mark_kit(&mut self, tag: Value, notes: Vec<String>) {
        let name = tag["id"].as_str().unwrap_or("").to_string();
        self.view["kit"] = tag;
        provenance::gen(&mut self.view, &format!("kit {name}"));
        let mut line = format!("kit {name}");
        if !notes.is_empty() {
            line.push_str(&format!(": {}", notes.join("; ")));
        }
        self.fixed.retain(|f| !f.starts_with("recipe "));
        self.fixed.insert(0, line);
    }

    /// Four real sizes (sizes.rs) for a tile the agent wrote: S and M derived from its spec where it gave
    /// none (each kept only when it passes the checks at its size), then the VIEWS lint. Kit and recipe
    /// tiles carry their own designs and are left as they are.
    pub(crate) fn four_sizes(&mut self) {
        if self.view.get("kit").is_some() || self.view.get("recipe").is_some() {
            return;
        }
        let size = self.view["size"].as_str().unwrap_or("2x1").to_string();
        let spec = self.view["spec"].clone();
        let mut views = self.view["views"].as_object().cloned().unwrap_or_default();
        let wanted = crate::sizes::derivable(&size);
        let mut made = Vec::new();
        for (at, candidates) in crate::sizes::derive(&spec) {
            if views.contains_key(at) || !wanted.contains(&at) {
                continue;
            }
            let fits = candidates.into_iter().find_map(|c| match check_views(&json!({ "views": { at: c } }), &size, &mut Vec::new()) {
                Ok((Some(v), _)) => v.get(at).cloned(),
                _ => None,
            });
            if let Some(v) = fits {
                views.insert(at.to_string(), v);
                made.push(at);
            }
        }
        if !made.is_empty() {
            self.view["views"] = Value::Object(views);
            self.fixed.push(format!(
                "views {} derived from the spec's hero so the tile shrinks honestly; write your own S/M/L/XL layouts to show more",
                made.join(", ")
            ));
        }
        self.lints.extend(crate::sizes::lint(&size, &spec, self.view["views"].as_object()));
    }

    /// A tile brought in from a .tile file (portable.rs): its provenance says so and names the file.
    pub(crate) fn mark_import(&mut self, file: &str) {
        let turn = json!({ "at": now_secs(), "kind": "import", "file": file });
        self.view["provenance"]["created"] = turn.clone();
        self.view["provenance"]["updated"] = turn;
        let via = self.view["provenance"]["gen"]["via"].as_str().unwrap_or("spec").to_string();
        provenance::gen(&mut self.view, &via);
    }

    /// A tile that tile_patch changed: what it was made from stays, the generation line says patch.
    pub(crate) fn mark_patch(&mut self, keep: &[(&str, Value)]) {
        for (k, v) in keep {
            if !v.is_null() && self.view.get(*k).is_none() {
                self.view[*k] = v.clone();
            }
        }
        provenance::gen(&mut self.view, "patch");
    }
}

/// Writes a validated tile; the replaced version (a deck's deck.json too) goes to history first.
pub(crate) fn write(p: &Prepared) -> Result<(), String> {
    write_noted(p, "replaced by render_ui").map(|_| ())
}

/// `write` with the note history keeps for the version it replaces; returns that version's number.
pub(crate) fn write_noted(p: &Prepared, note: &str) -> Result<Option<u32>, String> {
    let Prepared { id, view, state, collection, .. } = p;
    if let Some(c) = collection {
        crate::collections::ensure(c["name"].as_str().unwrap_or(""), &c["fields"])?;
    }
    history::push(id, note)?;
    let saved = history::latest(id);
    // State first: the shell reloads both when it sees view.json change.
    if let Some(st) = state {
        crate::fsops::write_json(&artifact::state_path(id), st)?;
    }
    if artifact::deck_path(id).exists() {
        std::fs::remove_file(artifact::deck_path(id)).map_err(|e| format!("could not replace the deck: {e}"))?;
    }
    artifact::write_view(id, view)?;
    crate::intents::remember(id, view);
    Ok(saved)
}

/// Writes a validated tile and says what happened.
pub(crate) fn place(p: Prepared) -> Result<String, String> {
    place_noted(p, "replaced by render_ui", None)
}

/// `place`, then the cell the agent asked for, then the desktop map (render_ui, tile_kit).
pub(crate) fn place_with_map(p: Prepared) -> Result<String, String> {
    let (id, view) = (p.id.clone(), p.view.clone());
    let text = place_at_cell(p)?;
    Ok(with_map(text, &id, Some(&view)))
}

/// `place`, then the cell asked for (a workspace's seed, the agent's `cell`).
pub(crate) fn place_at_cell(p: Prepared) -> Result<String, String> {
    let (id, view, cell) = (p.id.clone(), p.view.clone(), p.cell);
    let text = place(p)?;
    match cell {
        Some(cell) => Ok(format!("{text}
{}", layout::put(&id, &view, cell)?)),
        None => Ok(text),
    }
}

/// Writes a validated tile with the history note `note`; `head` replaces the first line of the result
/// (it may name the saved version as {version}).
pub(crate) fn place_noted(p: Prepared, note: &str, head: Option<&str>) -> Result<String, String> {
    let saved = write_noted(&p, note)?;
    let Prepared { id, view, fixed, lints, .. } = p;
    let size = view["size"].as_str().unwrap_or("2x1");
    let live = if view.get("source").is_some() { " The OS keeps it updated from its source; no need to refresh it yourself." } else { "" };
    let mut text = match head {
        Some(h) => h.replace("{version}", &saved.map_or("-".into(), |n| n.to_string())),
        None => format!("Tile \"{id}\" placed on the desktop ({size}).{live} Call again with the same id to update it."),
    };
    for f in &fixed {
        text.push_str(&format!("\nFIXED: {f}"));
    }
    for l in &lints {
        text.push_str(&format!("\nLINT: {l}"));
    }
    text.push('\n');
    text.push_str(&lang::footer());
    Ok(text)
}

/// The recipe's own designs for the sizes below `size` on the layout's ladder: what the tile shows when
/// the user makes it smaller.
fn recipe_variants(r: &recipes::Recipe, args: &Value, has_source: bool, data: Option<&Value>, size: &str) -> serde_json::Map<String, Value> {
    let Some(size) = os_bento::parse_size(size) else { return Default::default() };
    os_bento::ladder(size)
        .into_iter()
        .map(os_bento::size_text)
        .filter(|s| r.designed_for(s))
        .filter_map(|s| {
            let mut at = args.clone();
            at["size"] = Value::String(s.clone());
            let mut spec = recipes::expand(r, &at, has_source, data).ok().filter(|e| e.size == s)?.spec;
            spec::strip_emoji(&mut spec);
            taste::repair(&mut spec, "variant", &mut Vec::new());
            Some((s, spec))
        })
        .collect()
}

/// The result line with the desktop map after the change, when the shell has drawn the desktop.
pub(crate) fn with_map(text: String, id: &str, view: Option<&Value>) -> String {
    match layout::map_after(id, view) {
        Some(map) => format!("{text}\n{map}"),
        None => text,
    }
}

fn render_ui(args: &Value) -> Outcome {
    // A new tile is drawn as it is written (draft.rs): its sketch now, the tile once it is placed.
    let draft = Draft::begin(args, &normalize_id(arg(args, "id")).0);
    let placed = prepare(args)
        .map(|mut p| {
            p.four_sizes();
            p
        })
        .and_then(place_with_map);
    if let Some(d) = draft {
        d.end(&placed);
    }
    let text = placed?;
    crate::turnlog::rendered();
    ok(text)
}

fn remove_ui(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !artifact::slug_ok(id) {
        return Err("invalid id".into());
    }
    workspaces::check_remove(id)?;
    let Some(kind) = artifact::kind(id) else { return Err(format!("There is no tile named \"{id}\".")) };
    if kind == "deck" && arg(args, "kind") != "deck" {
        let n = artifact::read_deck(id).map_or(0, |d| d["slides"].as_array().map_or(0, Vec::len));
        return Err(format!("\"{id}\" is a deck with {n} slides. Call remove_ui with kind:\"deck\" if it really should go."));
    }
    let reason = match arg(args, "reason") {
        "" => "removed by the agent",
        r => r,
    };
    let entry = attic::store(&artifact::dir(id), id, reason, false)?;
    ok(with_map(format!("\"{id}\" moved to the attic as {entry} (restorable for 7 days)."), id, None))
}

/// At most `max` characters, with an ellipsis when cut.
fn short(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn list_ui(args: &Value) -> Outcome {
    let filter = arg(args, "workspace");
    if crate::turnlog::seen_unchanged(filter) {
        return ok("Unchanged since your last render or list_ui this turn: the tiles and the map are as that result showed.");
    }
    let pinned = artifact::pinned();
    let items: Vec<String> = all_views()
        .into_iter()
        .filter_map(|(id, v)| {
            let (tag, pass) = workspaces::tag(&id, &v, filter);
            pass.then_some((id, v, tag))
        })
        .map(|(id, v, tag)| {
            let kind = v["kind"].as_str().unwrap_or("tile");
            let what = if kind == "deck" {
                let deck = artifact::read_deck(&id).unwrap_or(Value::Null);
                format!(
                    "deck, {} slides, {}",
                    deck["slides"].as_array().map_or(0, Vec::len),
                    deck["phase"].as_str().unwrap_or("outline")
                )
            } else {
                format!("tile, {}", v["size"].as_str().unwrap_or("2x1"))
            };
            let material = v["material"].as_str().map(|m| format!(", {m}")).unwrap_or_default();
            let age = if v.get("source").is_some() {
                "live: refreshed by the OS, do not refresh".to_string()
            } else {
                format!("updated {} s ago", now_secs().saturating_sub(v["updated"].as_u64().unwrap_or(0)))
            };
            let state = artifact::read_state(&id).map(|st| format!(" state: {}", short(&st.to_string(), 300))).unwrap_or_default();
            let pin = if pinned.contains(&id) { " [pinned]" } else { "" };
            format!("- {id} : {} ({what}{material}, {age}){tag}{pin}{state}", v["title"].as_str().unwrap_or(""))
        })
        .collect();
    let list = if items.is_empty() { "The desktop has no agent tiles.".to_string() } else { items.join("\n") };
    ok(match layout::map_now() {
        Some(map) => format!("{list}\n{map}"),
        None => list,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_bad_id_error_names_what_the_agent_sent() {
        let err = |args: Value| prepare(&args).err().unwrap();
        assert!(err(json!({ "title": "Life", "spec": {} })).contains("received no id (the arguments were: spec, title)"));
        assert!(err(json!({ "id": "''", "title": "Life" })).contains("received \"''\""));
        assert!(err(json!({ "id": ["life"], "title": "Life" })).contains("received [\"life\"] (not a string)"));
        assert!(err(json!({})).contains("received no id (no arguments)"));
    }

    #[test]
    fn the_id_under_another_name_is_the_id() {
        let mut fixes = crate::autofix::Fixes::default();
        let mut a = json!({ "tile_id": "life", "title": "Life" });
        crate::autofix::args(&mut a, &mut fixes);
        assert_eq!(a["id"], "life");
        let mut a = json!({ "id": 7 });
        crate::autofix::args(&mut a, &mut fixes);
        assert_eq!(a["id"], "7");
    }

    #[test]
    fn views_are_checked_at_their_own_size() {
        let text = |t: &str| json!({ "type": "Text", "props": { "text": t } });
        let mut fixed = Vec::new();
        let (views, _) = check_views(&json!({ "views": { "1x1": text("Rain") } }), "2x2", &mut fixed).unwrap();
        assert_eq!(views.unwrap()["1x1"]["props"]["text"], "Rain");
        let err = check_views(&json!({ "views": { "9x9": text("a"), "2x2": text("b") } }), "2x2", &mut fixed).unwrap_err();
        assert!(err.contains("views.9x9: not a tile size") && err.contains("views.2x2: 2x2 is the tile's own size"), "{err}");
        assert_eq!(check_views(&json!({}), "2x1", &mut fixed).unwrap().0, None);
    }

    #[test]
    fn programs_are_run_once_when_rendered() {
        let state = json!({ "n": 0 });
        let ok = json!({ "every": { "ms": 20 }, "keys": ["space"], "logic": "function tick(s) s.n += 1 return s end function key(s, k) return s end" });
        assert_eq!(check_program(&ok, Some(&state)).unwrap(), vec!["EVERY 20 ms becomes 67 ms (at most 15 ticks a second)"]);
        let idle = json!({ "logic": "function tick(s) return s end" });
        assert!(check_program(&idle, Some(&state)).unwrap()[0].starts_with("LOGIC tick() never runs"));
        let deaf = json!({ "keys": ["left"], "logic": "function tick(s) return s end", "every": { "ms": 100 } });
        assert!(check_program(&deaf, Some(&state)).unwrap_err().contains("needs function key"));
        let broken = json!({ "every": { "ms": 100 }, "logic": "function tick(s) return s.x.y end" });
        assert!(check_program(&broken, Some(&state)).unwrap_err().starts_with("Invalid tile"));
        let forever = json!({ "every": { "ms": 100 }, "logic": "function tick(s) while true do end end" });
        assert!(check_program(&forever, Some(&state)).is_err());
        assert!(check_program(&json!({}), None).unwrap().is_empty());
    }

    #[test]
    fn watch_sources_are_files_under_home_or_reading_commands() {
        assert!(check_source(&json!({ "watch": "~/Downloads" })).is_ok());
        assert!(check_source(&json!({ "watch": ["df", "-h", "/"] })).is_ok());
        assert!(check_source(&json!({ "watch": "/etc/passwd" })).is_err());
        assert!(check_source(&json!({ "watch": ["rm", "-rf", "~"] })).is_err());
        assert_eq!(source_every(&json!({ "watch": ["df"] })), 10);
        assert_eq!(source_every(&json!({ "watch": ["gh", "api", "/notifications"], "every": 5 })), 120);
    }

    #[test]
    fn calendar_sources_and_the_kits_that_use_them() {
        assert!(check_source(&json!({ "calendar": "upcoming" })).is_ok());
        assert!(check_source(&json!({ "calendar": "upcoming", "days": 30 })).is_ok());
        assert!(check_source(&json!({ "calendar": "past" })).is_err());
        assert!(check_source(&json!({ "calendar": "upcoming", "days": 0 })).is_err());
        assert!(check_source(&json!({ "calendar": "upcoming", "days": 61 })).is_err());
        assert!(check_source(&json!({ "calendar": "upcoming", "command": "date" })).is_err(), "one kind only");
        assert_eq!(source_every(&json!({ "calendar": "upcoming" })), 300);
        assert_eq!(source_every(&json!({ "calendar": "upcoming", "every": 5 })), 30);
        for id in ["today", "month"] {
            let kit = crate::kits::gallery::KITS.iter().find(|k| k.id == id).unwrap();
            let e = crate::kits::expand_in(kit, Some(&json!({})), "", false).unwrap();
            assert_eq!(e.args["source"]["calendar"], "upcoming", "{id}");
            assert!(check_source(&e.args["source"]).is_ok(), "{id}");
        }
        // The probe reads a home's calendars and reminders as the shell will.
        let home = std::env::temp_dir().join(format!("os-mcp-cal-probe-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".local/share/os")).unwrap();
        std::fs::write(home.join(".local/share/os/calendar.ics"), "BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20261210\nSUMMARY:Holiday\nEND:VEVENT\n").unwrap();
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 6).unwrap().and_hms_opt(9, 0, 0).unwrap();
        let v = crate::probe::calendar(&json!({ "calendar": "upcoming", "days": 7 }), &home, now);
        assert_eq!(v["items"][0]["text"], "Holiday");
        assert_eq!(v["items"][0]["all_day"], true);
        assert!(crate::probe::calendar(&json!({ "calendar": "upcoming", "days": 3 }), &home, now)["items"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_clipboard_is_never_a_source() {
        for src in [json!({ "clipboard": true }), json!({ "command": "wl-paste -n", "every": 2 }), json!({ "command": "cat ~/.local/state/os/clipboard/*.txt" })] {
            let err = check_source(&src).unwrap_err();
            assert!(err.contains("never polls the clipboard") && err.contains("\"paste\""), "{src}: {err}");
        }
        assert!(check_source(&json!({ "windows": true })).is_ok());
        assert!(check_source(&json!({ "command": "date +%s" })).is_ok());
        assert_eq!(check_source(&json!({ "windows": true, "every": 1 })).unwrap(), vec!["SOURCE EVERY 1 s becomes 2 s (urls and the calendar 30-86400, a file 5-, windows and a watched command 2-, command and media 1-86400)"]);
    }
}

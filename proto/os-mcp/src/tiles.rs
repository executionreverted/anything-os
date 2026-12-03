//! Tiles on the desktop: render_ui, remove_ui, list_ui.
use crate::artifact::{self, all_views, writable_id};
use crate::paths::{expand_home, now_secs};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::spec::{self, Report, TileContext};
use crate::{attic, brief, history, lang};
use serde_json::{json, Value};

/// Bento grid sizes: columns x rows (6-column grid, one row is ~170 px).
pub const SIZES: &[&str] = &["1x1", "2x1", "3x1", "2x2", "1x2", "3x2", "4x2", "6x1"];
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
        describe: || "Lists the tiles and decks on the desktop with their ids, kinds, titles, sizes, materials and age.".into(),
        schema: || object(json!({}), &[]),
        run: list_ui,
    },
];

fn describe_render_ui() -> String {
    format!(
        "{}\n\nPuts a tile on the OS desktop. The desktop is a vertically scrolling 6-column bento grid; it is a living \
         desktop, not a chat app. When the user wants to see, monitor or use something, use this instead of answering \
         with text. Calling it again with the same id updates the tile (the old version goes to its history). The OS \
         draws the tile frame and title: do not put a Card at the root of the spec, write the content directly.\n\
         spec is an element tree: {{\"type\": ..., \"props\": {{...}}, \"children\": [...]}}. Every element also takes \
         key, min, span, grow and menu. There are no colour props.\nComponents (* = required):\n{}tone values: {}. \
         Red comes only from tone accent/warn/bad, a Gauge or Progress past warn, a Chart highlight, a Timeline now or \
         a Shape item with accent:true: at most one per tile.\nsize (columns x rows): {}.\n\
         material: glass (numbers, the default for data), solid (chosen automatically for prose), ceramic (a light \
         slab: only today's single most important fact). motion: {{appear: print|grow|none, update: roll|flash|none}}. \
         salience: ambient|normal|notable (how loudly the OS announces the tile; sound and motion are automatic).\n\
         LIVE DATA: for anything that changes over time (weather, prices, server status, feeds), add a `source` \
         instead of hardcoding values. The OS polls it every `every` seconds and re-renders the tile; you are not \
         involved again unless the user asks. source = {{\"url\": \"https://...\", \"every\": 600, \"headers\": {{...}}}} \
         (JSON response, every >= 30) or {{\"command\": \"shell command printing JSON\", \"every\": 60}} (every >= 1) or \
         {{\"media\": true, \"player\": \"spotify\"}} (what a music player is playing, every 1 s by default). Sources \
         faster than 30 s are polled only while the tile is on screen. Non-JSON output becomes {{\"text\": ...}}. Bind values in any spec string with {{{{path}}}} using dots and [index], e.g. \
         \"{{{{current.temperature_2m|round}}}}\"; filters: round upper time fixed:N pct take:N tail:N pluck:key last max \
         min sum abs sign day date ago. A string that is exactly \"{{{{path}}}}\" takes the raw value (e.g. a List's items \
         array). CLOCK: {{{{clock}}}} is the local time in every tile, with or without a source, and redraws with the \
         minute: {{{{clock|time}}}} (14:32), {{{{clock|day}}}} (THU / PER), {{{{clock|date}}}} (3 DEC / 3 ARA); \
         {{{{ts|ago}}}} turns a source timestamp (ISO or unix seconds) into 5 MIN AGO / 5 DK ÖNCE. Never type the current \
         time, weekday or date as text: render_ui rejects it. Secrets: write ${{NAME}} (filled from the user's secrets.env), never the key itself. Prefer keyless APIs \
         (weather: api.open-meteo.com). Check the URL with curl first so the paths are right. Numbers from a file the \
         user named: set data_file to its path.\n\
         CONTEXT MENUS: everything on the OS has a right-click menu. The OS adds its own items (open, refer in chat, \
         refresh, resize, move to attic); add the ones that make sense with `menu`, and for a single element with \
         props.menu. Items: {{\"label\", \"prompt\"}} (asks you), {{\"label\", \"url\"}} (opens in the browser), \
         {{\"label\", \"copy\"}} (copies text), {{\"label\", \"ask\"}} (prefills the input); optional \"danger\": true. \
         Max 8, short labels, {{{{path}}}} bindings work.\n\
         DIRECT ACTIONS: a Button with `run` (an argv array, never a shell string, no {{{{bindings}}}} in it) is run by \
         the OS itself on click, with no agent turn; then the tile's source refreshes at once. Use it for controller \
         tiles (media, volume, brightness). Allowed: {}.\n\
         MEDIA (\"make a Spotify tile\", \"media player\"): one call. Source {{\"media\": true}} yields status, playing, \
         title, artist, album, art, position, length, progress (0-100), time, toggle (Play/Pause word) and player; \
         with no player the title says Nothing playing (the empty state). Image tone:\"color\" shows the cover art. \
         For Spotify add \"player\": \"spotify\" and -p spotify in run; for any player leave both out. Example:\n{}\n\
         The result lists LINT lines (fix them) and ends with LANG: the language to write in.\n\
         Example (2x1): {{\"type\":\"Stack\",\"props\":{{\"direction\":\"horizontal\",\"gap\":24}},\"children\":[{{\"type\":\
         \"Metric\",\"props\":{{\"label\":\"CPU\",\"value\":\"{{{{cpu|round}}}}\",\"unit\":\"%\"}}}},{{\"type\":\"Metric\",\
         \"props\":{{\"label\":\"Disk\",\"value\":\"{{{{disk|round}}}}\",\"unit\":\"%\",\"tone\":\"warn\"}}}}]}}",
        brief::DESIGN_BRIEF,
        spec::catalog_text(),
        spec::tones().join(", "),
        SIZES.join(", "),
        brief::ACTION_RULES,
        brief::media_example(&crate::paths::ui_lang())
    )
}

pub(crate) fn schema_render_ui() -> Value {
    object(
        json!({
            "id": { "type": "string", "description": "short, stable id (lowercase, dashes). E.g. server-status" },
            "title": { "type": "string", "description": "short tile label (e.g. Istanbul, Servers)" },
            "size": { "type": "string", "enum": SIZES, "description": "tile size (default 2x1)" },
            "spec": { "type": "object", "description": "element tree" },
            "detail": {
                "type": "object",
                "description": "optional focus view shown when the user opens the tile: an element tree with the same \
                    components as spec (bindings and source data apply too). Give it when the tile summarizes something \
                    bigger: the full list or table, extra metrics, explanations, sources, buttons. Omit it when the tile \
                    already shows everything (such tiles then simply don't open)."
            },
            "material": { "type": "string", "enum": MATERIALS },
            "motion": {
                "type": "object",
                "properties": { "appear": { "type": "string", "enum": APPEAR }, "update": { "type": "string", "enum": UPDATE } }
            },
            "salience": { "type": "string", "enum": SALIENCE },
            "menu": {
                "type": "array",
                "description": "optional right-click menu items for the tile: [{label, prompt|url|copy|ask, danger?}]",
                "items": { "type": "object" }
            },
            "source": {
                "type": "object",
                "description": "optional live data source polled by the OS: {url, every, headers}, {command, every} or {media: true, player}",
                "properties": {
                    "url": { "type": "string" },
                    "command": { "type": "string" },
                    "media": { "type": "boolean", "description": "true: what an MPRIS player is playing (see MEDIA in the description)" },
                    "player": { "type": "string", "description": "with media: the player to follow, e.g. spotify (default: the first player)" },
                    "every": { "type": "integer", "description": "seconds between refreshes: url 30-86400 (default 600), command 1-86400 (default 600), media 1-86400 (default 1)" },
                    "headers": { "type": "object" }
                }
            },
            "data_file": { "type": "string", "description": "the file the user named that the tile's numbers come from" },
            "replace_kind": { "type": "boolean", "description": "true to replace a deck with this tile" }
        }),
        &["id", "title", "spec"],
    )
}

fn check_enum(args: &Value, key: &str, allowed: &[&str]) -> Result<Option<String>, String> {
    match opt(args, key) {
        None => Ok(None),
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(Some(s.clone())),
        Some(v) => Err(format!("{key}: {v} is not one of {}", allowed.join(", "))),
    }
}

/// Refresh interval in seconds, as the shell applies it: urls 30..86400 (default 600), local sources
/// (command, media) 1..86400 (defaults 600 and 1).
pub fn source_every(src: &Value) -> u64 {
    let (min, default) = if src.get("url").is_some() {
        (30, 600)
    } else if src.get("media").is_some() {
        (1, 1)
    } else {
        (1, 600)
    };
    src["every"].as_u64().unwrap_or(default).clamp(min, 86_400)
}

/// A source is exactly one of: url (http/https), command (a shell command printing JSON) or media
/// (true; optional player). Returns lint lines for values the shell will adjust.
fn check_source(src: &Value) -> Result<Vec<String>, String> {
    let url = src.get("url").and_then(Value::as_str);
    let cmd = src.get("command").and_then(Value::as_str);
    let media = src.get("media").filter(|v| !v.is_null());
    match (url, cmd, media) {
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
        _ => return Err("source needs exactly one of: url (http/https), command (a shell command printing JSON) or media: true".into()),
    }
    let mut lints = Vec::new();
    match src.get("every").filter(|v| !v.is_null()) {
        None => {}
        Some(e) if e.as_u64().is_none() => return Err(format!("source.every: whole seconds, got {e}")),
        Some(e) => {
            let (asked, used) = (e.as_u64().unwrap_or(0), source_every(src));
            if asked != used {
                lints.push(format!("SOURCE EVERY {asked} s becomes {used} s (urls 30-86400, command and media 1-86400)"));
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

/// A validated tile that is ready to write; render_ui and render_many share this path.
pub(crate) struct Prepared {
    pub(crate) id: String,
    view: Value,
    lints: Vec<String>,
}

pub(crate) fn prepare(args: &Value) -> Result<Prepared, String> {
    let id = arg(args, "id");
    writable_id(id)?;
    if artifact::kind(id).as_deref() == Some("deck") && opt(args, "replace_kind").and_then(Value::as_bool) != Some(true) {
        let n = artifact::read_deck(id).map_or(0, |d| d["slides"].as_array().map_or(0, Vec::len));
        return Err(format!("\"{id}\" is a deck with {n} slides. Pick another id, or pass replace_kind:true to replace the deck."));
    }
    let mut spec = args.get("spec").cloned().unwrap_or(Value::Null);
    let mut detail = opt(args, "detail").cloned();
    let mut menu = opt(args, "menu").cloned();
    let mut title = Value::String(args.get("title").and_then(Value::as_str).unwrap_or(id).to_string());
    let emoji = spec::strip_emoji(&mut spec)
        + detail.as_mut().map_or(0, spec::strip_emoji)
        + menu.as_mut().map_or(0, spec::strip_emoji)
        + spec::strip_emoji(&mut title);

    let report = Report::check(&spec, "spec");
    let detail_report = detail.as_ref().map(|d| Report::check(d, "detail"));
    let mut errors = report.errors.clone();
    errors.extend(detail_report.iter().flat_map(|r| r.errors.clone()));
    if let Some(now) = spec::Clock::now() {
        errors.extend(spec::static_times(&report, now));
        errors.extend(detail_report.iter().flat_map(|r| spec::static_times(r, now)));
    }
    if let Some(m) = &menu {
        spec::validate_menu(m, "menu", &mut errors);
    }
    if !errors.is_empty() {
        return Err(format!("Invalid tile, fix it and try again:\n{}", errors.join("\n")));
    }
    let source = opt(args, "source").cloned();
    let source_lints = match &source {
        Some(src) => check_source(src)?,
        None => Vec::new(),
    };
    let material = check_enum(args, "material", MATERIALS)?;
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
    let size = arg(args, "size");
    let size = if SIZES.contains(&size) { size } else { "2x1" };

    let title_text = title.as_str().unwrap_or(id).to_string();
    let source_every = source.as_ref().map(source_every);
    let cx = TileContext { title: &title_text, size, material: material.as_deref(), source_every, data_file: data_file.is_some() };
    let mut lints = spec::lint_tile(&report, &cx);
    lints.extend(source_lints);
    lints.extend(detail_report.iter().flat_map(|r| r.lints.clone()));
    lints.extend(ceramic_lint(id, material.as_deref()));
    if emoji > 0 {
        lints.push(format!("EMOJI {emoji} stripped"));
    }

    let mut view = json!({ "id": id, "kind": "tile", "title": title_text, "size": size, "spec": spec, "updated": now_secs() });
    for (key, value) in [
        ("detail", detail),
        ("menu", menu),
        ("source", source),
        ("motion", motion),
        ("material", material.map(Value::String)),
        ("salience", salience.map(Value::String)),
        ("data_file", data_file.map(Value::String)),
    ] {
        if let Some(v) = value {
            view[key] = v;
        }
    }
    Ok(Prepared { id: id.to_string(), view, lints })
}

/// Writes a validated tile; the replaced version (a deck's deck.json too) goes to history first.
pub(crate) fn place(p: Prepared) -> Result<String, String> {
    let Prepared { id, view, lints } = p;
    history::push(&id, "replaced by render_ui")?;
    if artifact::deck_path(&id).exists() {
        std::fs::remove_file(artifact::deck_path(&id)).map_err(|e| format!("could not replace the deck: {e}"))?;
    }
    artifact::write_view(&id, &view)?;

    let size = view["size"].as_str().unwrap_or("2x1");
    let live = if view.get("source").is_some() { " The OS keeps it updated from its source; no need to refresh it yourself." } else { "" };
    let mut text = format!("Tile \"{id}\" placed on the desktop ({size}).{live} Call again with the same id to update it.");
    for l in &lints {
        text.push_str(&format!("\nLINT: {l}"));
    }
    text.push('\n');
    text.push_str(&lang::footer());
    Ok(text)
}

fn render_ui(args: &Value) -> Outcome {
    ok(place(prepare(args)?)?)
}

fn remove_ui(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !artifact::slug_ok(id) {
        return Err("invalid id".into());
    }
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
    ok(format!("\"{id}\" moved to the attic as {entry} (restorable for 7 days)."))
}

fn list_ui(_: &Value) -> Outcome {
    let items: Vec<String> = all_views()
        .into_iter()
        .map(|(id, v)| {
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
            format!("- {id} : {} ({what}{material}, {age})", v["title"].as_str().unwrap_or(""))
        })
        .collect();
    ok(if items.is_empty() { "The desktop has no agent tiles.".into() } else { items.join("\n") })
}

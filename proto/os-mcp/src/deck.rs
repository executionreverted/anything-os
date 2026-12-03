//! Decks: create_deck (outline, then build after the user chooses), update_slide, get_deck, play_deck and
//! export_deck. ~/artifacts/<id>/deck.json holds the deck; view.json (`kind: deck`) is its desktop tile.
//! The stage never opens from here: play_deck and a finished build only offer a PRESENT chip.
use crate::artifact::{self, writable_id};
use crate::deck_lint::{self, SlideFacts};
use crate::paths::{expand_home, is_plain_home_path, normalize, now_secs, ui_lang};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::spec::{self, Report};
use crate::{brief, history, inbox, lang, preview};
use serde_json::{json, Map, Value};

pub const MOVES: &[&str] = &[
    "giant-number", "full-bleed-dither", "split-hatch", "timeline", "quote-ceramic", "chart-hero", "pattern", "glyph", "list",
];
pub const LAYOUTS: &[&str] = &["title", "statement", "number", "split", "grid", "chart", "image-full", "quote", "list", "free"];
/// One stage light per deck (the owner's choice); "stage" itself is the presentation's own preset.
pub const LIGHTS: &[&str] = &["rest", "key_left", "top", "right", "low", "center"];
const BEATS: &[&str] = &["hook", "tension", "evidence", "turn", "close"];
const SLIDE_KEYS: &[&str] = &["id", "move", "layout", "title", "spec", "transition", "build", "notes"];
const MAX_SLIDES: usize = 40;

pub const TOOLS: &[Tool] = &[
    Tool { name: "create_deck", describe: describe_create_deck, schema: schema_create_deck, run: create_deck },
    Tool {
        name: "update_slide",
        describe: || {
            "Changes one slide of a built deck: `set` replaces the given slide fields (spec is replaced whole), \
             `insert` adds a new slide after it (slide 0 = at the start), `remove` deletes it. The previous deck goes \
             to its history (revert undoes it). Returns the deck lint."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string" },
                    "slide": { "description": "1-based slide number, or the slide id", "type": ["integer", "string"] },
                    "set": { "type": "object", "description": "slide fields to replace" },
                    "insert": { "type": "object", "description": "a whole new slide, inserted after `slide`" },
                    "remove": { "type": "boolean" }
                }),
                &["id", "slide"],
            )
        },
        run: update_slide,
    },
    Tool {
        name: "get_deck",
        describe: || "Returns a deck's deck.json: phase, arc, signature, light and every slide.".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: get_deck,
    },
    Tool {
        name: "play_deck",
        describe: || {
            "Offers to present a built deck: puts a PRESENT chip in the tray. The stage opens only when the user \
             presses it; never claim it is already showing."
                .into()
        },
        schema: || object(json!({ "id": { "type": "string" }, "slide": { "type": "integer", "description": "1-based start slide" } }), &["id"]),
        run: play_deck,
    },
    Tool {
        name: "export_deck",
        describe: || {
            "Exports a built deck as a searchable PDF (16:9 pages, plus <title>.notes.md with the speaker notes). \
             Default output: ~/Documents/<id>.pdf. An existing file there goes to the attic first."
                .into()
        },
        schema: || object(json!({ "id": { "type": "string" }, "out": { "type": "string", "description": "output .pdf path under ~" } }), &["id"]),
        run: export_deck,
    },
];

fn describe_create_deck() -> String {
    format!(
        "{}\n\nCreates a presentation in two phases.\n\
         1) phase \"outline\": id, title, lang, arc, signature, slides [{{title, move}}], optional audience, length and \
         light. arc has one line per slide starting with its beat (hook, tension, evidence, turn, close), e.g. \
         \"hook: the bill doubled\". signature names the one bold move the deck is remembered for and starts with its \
         move, e.g. \"giant-number: 2x\". The OS shows a 2x2 outline tile and offers BUILD, SHORTER, MORE DATA, CHANGE \
         ANGLE. Stop there and wait for the user's choice.\n\
         2) phase \"build\" (only after the user chose BUILD): id and slides [{{id, move, layout, title, spec, transition, \
         build, notes}}]. spec is an element tree with the render_ui components; give shared elements the same `key` so \
         they morph between slides. The OS lints the deck and offers PRESENT, EXPORT PDF, EDIT TONE.\n\
         moves: {}. layouts: {}. light (one per deck, never per slide): {}. transition: morph|cut.\n\
         Numbers on slides follow the brief: from a data_file the user named, or est:true. \
         Call get_design_guide topic deck for the full rules. The result ends with LANG.",
        brief::DESIGN_BRIEF,
        MOVES.join(", "),
        LAYOUTS.join(", "),
        LIGHTS.join(", ")
    )
}

fn schema_create_deck() -> Value {
    object(
        json!({
            "phase": { "type": "string", "enum": ["outline", "build"] },
            "id": { "type": "string", "description": "short, stable id (lowercase, dashes), e.g. q4-plan" },
            "title": { "type": "string" },
            "audience": { "type": "string" },
            "length": { "type": "string", "description": "e.g. 5 min" },
            "lang": { "type": "string", "enum": ["en", "tr"] },
            "arc": { "type": "array", "items": { "type": "string" } },
            "signature": { "type": "string" },
            "light": { "type": "string", "enum": LIGHTS },
            "slides": { "type": "array", "items": { "type": "object" } },
            "data_file": { "type": "string", "description": "the file the user named that the numbers come from" },
            "replace_kind": { "type": "boolean", "description": "true to replace a tile with this deck" }
        }),
        &["phase", "id"],
    )
}

fn create_deck(args: &Value) -> Outcome {
    let id = arg(args, "id");
    writable_id(id)?;
    match arg(args, "phase") {
        "outline" => outline(id, args),
        "build" => build(id, args),
        other => Err(format!("phase must be outline or build, not \"{other}\"")),
    }
}

fn check_light(args: &Value, current: Option<&str>) -> Result<String, String> {
    match arg(args, "light") {
        "" => Ok(current.unwrap_or("center").to_string()),
        l if LIGHTS.contains(&l) => Ok(l.to_string()),
        l => Err(format!("light \"{l}\" is not one of {}", LIGHTS.join(", "))),
    }
}

fn check_data_file(args: &Value) -> Result<Option<String>, String> {
    match arg(args, "data_file") {
        "" => Ok(None),
        f if expand_home(f).is_file() => Ok(Some(f.to_string())),
        f => Err(format!("data_file {f} does not exist")),
    }
}

fn outline(id: &str, args: &Value) -> Outcome {
    if artifact::kind(id).as_deref() == Some("tile") && opt(args, "replace_kind").and_then(Value::as_bool) != Some(true) {
        return Err(format!("\"{id}\" is a tile. Pick another id, or pass replace_kind:true to replace it with a deck."));
    }
    let title = arg(args, "title");
    if title.is_empty() {
        return Err("outline needs a title".into());
    }
    let deck_lang = match arg(args, "lang") {
        "" => ui_lang(),
        l @ ("en" | "tr") => l.to_string(),
        l => return Err(format!("lang \"{l}\" is not en or tr")),
    };
    let slides = args.get("slides").and_then(Value::as_array).ok_or("outline needs slides [{title, move}]")?;
    if !(3..=MAX_SLIDES).contains(&slides.len()) {
        return Err(format!("an outline has 3 to {MAX_SLIDES} slides, not {}", slides.len()));
    }
    let mut errors = Vec::new();
    let mut outline_slides = Vec::new();
    for (i, s) in slides.iter().enumerate() {
        let t = s["title"].as_str().unwrap_or("").trim();
        let mv = s["move"].as_str().unwrap_or("");
        if t.is_empty() {
            errors.push(format!("slides[{i}]: needs a title"));
        }
        if !MOVES.contains(&mv) {
            errors.push(format!("slides[{i}]: move \"{mv}\" is not one of {}", MOVES.join(", ")));
        }
        outline_slides.push(json!({ "title": t, "move": mv }));
    }
    let arc: Vec<String> = args.get("arc").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if arc.len() != slides.len() {
        errors.push(format!("arc needs one line per slide ({} lines for {} slides)", arc.len(), slides.len()));
    }
    for (i, line) in arc.iter().enumerate() {
        let beat = line.split(':').next().unwrap_or("").trim().to_lowercase();
        if !BEATS.contains(&beat.as_str()) {
            errors.push(format!("arc[{i}]: start with a beat ({}): \"{line}\"", BEATS.join(", ")));
        }
    }
    let signature = arg(args, "signature");
    let sig_move = signature.split(':').next().unwrap_or("").trim();
    if !MOVES.contains(&sig_move) {
        errors.push(format!("signature must start with a move, e.g. \"giant-number: 2x\" ({})", MOVES.join(", ")));
    }
    let light = check_light(args, None)?;
    let data_file = check_data_file(args)?;
    if !errors.is_empty() {
        return Err(format!("Invalid outline, fix it and try again:\n{}", errors.join("\n")));
    }

    let facts: Vec<SlideFacts> = outline_slides
        .iter()
        .map(|s| SlideFacts { title: s["title"].as_str().unwrap_or(""), mv: s["move"].as_str().unwrap_or(""), layout: None, spec: None, report: None })
        .collect();
    let mut lints = deck_lint::lint(&facts, signature, &deck_lang, data_file.is_some());
    if let Some(l) = lang::detect(&format!("{title} {}", arc.join(" "))).filter(|l| *l != deck_lang) {
        lints.push(format!("LANG outline reads {l}; the deck language is {deck_lang}"));
    }

    let mut deck = json!({
        "id": id, "title": title, "lang": deck_lang, "arc": arc, "signature": signature, "light": light,
        "phase": "outline", "slides": outline_slides,
    });
    for key in ["audience", "length"] {
        if !arg(args, key).is_empty() {
            deck[key] = json!(arg(args, key));
        }
    }
    if let Some(f) = data_file {
        deck["data_file"] = json!(f);
    }
    history::push(id, "replaced by create_deck outline")?;
    artifact::write_deck(id, &deck)?;
    write_tile(id, &deck)?;
    let send = |label: &str, what: &str| json!({ "key": label, "send": format!("{}: {what}", label.replace('_', " ").to_uppercase()) });
    inbox::offer(
        &format!("deck-{id}"),
        title,
        vec![
            json!({ "key": "build", "primary": true, "send": format!("BUILD: build the deck {id} from its outline (create_deck phase build).") }),
            send("shorter", &format!("make the outline of deck {id} shorter (create_deck phase outline).")),
            send("more_data", &format!("find more data for deck {id}, then outline it again.")),
            send("change_angle", &format!("outline deck {id} again from a different angle.")),
        ],
    )?;
    let mut text = format!(
        "Outline \"{id}\" placed ({} slides). The user now chooses BUILD, SHORTER, MORE DATA or CHANGE ANGLE: stop here \
         and wait for that choice before create_deck phase build.",
        facts.len()
    );
    push_lints(&mut text, &lints);
    text.push('\n');
    text.push_str(&lang::footer());
    ok(text)
}

/// Validates one built slide; returns the cleaned slide or the errors.
fn check_slide(s: &Value, at: &str, errors: &mut Vec<String>) -> Value {
    let Some(obj) = s.as_object() else {
        errors.push(format!("{at}: a slide is an object"));
        return Value::Null;
    };
    for k in obj.keys() {
        if k == "light" {
            errors.push(format!("{at}.light: the light is set once per deck (create_deck light), not per slide"));
        } else if !SLIDE_KEYS.contains(&k.as_str()) {
            errors.push(format!("{at}.{k}: unknown slide field ({})", SLIDE_KEYS.join(", ")));
        }
    }
    let mut slide: Map<String, Value> = obj.iter().filter(|(k, _)| SLIDE_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let field = |k: &str| slide.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if !artifact::slug_ok(&field("id")) {
        errors.push(format!("{at}.id: a short slide id (lowercase, digits, dashes), e.g. s3"));
    }
    if !MOVES.contains(&field("move").as_str()) {
        errors.push(format!("{at}.move: one of {}", MOVES.join(", ")));
    }
    if !LAYOUTS.contains(&field("layout").as_str()) {
        errors.push(format!("{at}.layout: one of {}", LAYOUTS.join(", ")));
    }
    match slide.get("transition").and_then(Value::as_str) {
        None => {
            slide.insert("transition".into(), json!("morph"));
        }
        Some("morph" | "cut") => {}
        Some(t) => errors.push(format!("{at}.transition: \"{t}\" is not morph or cut")),
    }
    if slide.get("build").map_or(false, |b| !b.is_boolean()) {
        errors.push(format!("{at}.build: true or false"));
    }
    if !slide.get("spec").map_or(false, Value::is_object) {
        errors.push(format!("{at}.spec: an element tree"));
    }
    let mut slide = Value::Object(slide);
    spec::strip_emoji(&mut slide);
    slide
}

/// Checks every slide and returns the deck lint; errors reject the change.
fn check_slides(deck: &Value) -> Result<Vec<String>, String> {
    let slides = deck["slides"].as_array().map(Vec::as_slice).unwrap_or_default();
    let reports: Vec<Report> = slides.iter().enumerate().map(|(i, s)| Report::check(&s["spec"], &format!("slides[{i}].spec"))).collect();
    let mut errors: Vec<String> = reports.iter().flat_map(|r| r.errors.clone()).collect();
    let mut ids = std::collections::HashSet::new();
    for s in slides {
        if !ids.insert(s["id"].as_str().unwrap_or("")) {
            errors.push(format!("slide id \"{}\" is used twice", s["id"].as_str().unwrap_or("")));
        }
    }
    if !errors.is_empty() {
        return Err(format!("Invalid slides, fix them and try again:\n{}", errors.join("\n")));
    }
    let facts: Vec<SlideFacts> = slides
        .iter()
        .zip(&reports)
        .map(|(s, r)| SlideFacts {
            title: s["title"].as_str().unwrap_or(""),
            mv: s["move"].as_str().unwrap_or(""),
            layout: s["layout"].as_str(),
            spec: Some(&s["spec"]),
            report: Some(r),
        })
        .collect();
    Ok(deck_lint::lint(&facts, deck["signature"].as_str().unwrap_or(""), deck["lang"].as_str().unwrap_or("en"), deck.get("data_file").is_some()))
}

fn build(id: &str, args: &Value) -> Outcome {
    let mut deck = artifact::read_deck(id).ok_or_else(|| format!("\"{id}\" has no outline: call create_deck phase outline first."))?;
    let slides = args.get("slides").and_then(Value::as_array).ok_or("build needs slides [{id, move, layout, title, spec, ...}]")?;
    if slides.is_empty() || slides.len() > MAX_SLIDES {
        return Err(format!("a deck has 1 to {MAX_SLIDES} slides"));
    }
    let mut errors = Vec::new();
    let built: Vec<Value> = slides.iter().enumerate().map(|(i, s)| check_slide(s, &format!("slides[{i}]"), &mut errors)).collect();
    if !errors.is_empty() {
        return Err(format!("Invalid slides, fix them and try again:\n{}", errors.join("\n")));
    }
    deck["light"] = json!(check_light(args, deck["light"].as_str())?);
    if let Some(f) = check_data_file(args)? {
        deck["data_file"] = json!(f);
    }
    deck["slides"] = json!(built);
    deck["phase"] = json!("built");
    let lints = check_slides(&deck)?;
    history::push(id, "replaced by create_deck build")?;
    artifact::write_deck(id, &deck)?;
    write_tile(id, &deck)?;
    inbox::offer(
        &format!("deck-{id}"),
        deck["title"].as_str().unwrap_or(id),
        vec![
            json!({ "key": "present", "primary": true, "run": format!("/present {id}") }),
            json!({ "key": "export_pdf", "send": format!("EXPORT PDF: export deck {id} (export_deck).") }),
            json!({ "key": "edit_tone", "send": format!("EDIT TONE: ask me how deck {id} should sound, then update its slides.") }),
        ],
    )?;
    let mut text = format!(
        "Deck \"{id}\" built: {} slides. The user can PRESENT, EXPORT PDF or EDIT TONE; the stage opens only when they \
         press PRESENT.",
        built.len()
    );
    push_lints(&mut text, &lints);
    text.push('\n');
    text.push_str(&preview::measure_deck(id));
    text.push('\n');
    text.push_str(&lang::footer());
    ok(text)
}

/// The deck's desktop tile: numbered slide titles, each with its arc beat while it is an outline (the shell
/// draws decks with their own chrome).
fn write_tile(id: &str, deck: &Value) -> Result<(), String> {
    let slides = deck["slides"].as_array().map(Vec::as_slice).unwrap_or_default();
    let items = tile_items(deck);
    let idea = deck["signature"].as_str().and_then(|s| s.split_once(':')).map(|(_, idea)| idea.trim()).unwrap_or("");
    let mut children = vec![json!({ "type": "List", "props": { "items": items } })];
    if !idea.is_empty() {
        children.push(json!({ "type": "Text", "props": { "text": idea, "tone": "muted", "size": "sm" } }));
    }
    let view = json!({
        "id": id,
        "kind": "deck",
        "title": deck["title"],
        "size": "2x2",
        "spec": { "type": "Stack", "props": { "direction": "vertical", "gap": 8 }, "children": children },
        "deck": { "phase": deck["phase"], "slides": slides.len() },
        "updated": now_secs(),
    });
    artifact::write_view(id, &view)
}

/// The deck tile's lines: "01  HOOK · title", the beat label in the deck's language while it is an outline.
fn tile_items(deck: &Value) -> Vec<String> {
    let deck_lang = deck["lang"].as_str().unwrap_or("en");
    let beat = |i: usize| match deck["phase"].as_str() {
        Some("outline") => {
            let (b, _) = deck["arc"][i].as_str()?.split_once(':')?;
            lang::beat_label(b, deck_lang).map(|label| format!("{label} · "))
        }
        _ => None,
    };
    let slides = deck["slides"].as_array().map(Vec::as_slice).unwrap_or_default();
    slides.iter().enumerate().map(|(i, s)| format!("{:02}  {}{}", i + 1, beat(i).unwrap_or_default(), s["title"].as_str().unwrap_or(""))).collect()
}

fn push_lints(text: &mut String, lints: &[String]) {
    for l in lints {
        text.push_str(&format!("\nLINT: {l}"));
    }
}

/// A built deck, or why it is not one.
fn built_deck(id: &str) -> Result<Value, String> {
    if !artifact::slug_ok(id) {
        return Err("invalid id".into());
    }
    let deck = artifact::read_deck(id).ok_or_else(|| format!("There is no deck named \"{id}\"."))?;
    if deck["phase"] != "built" {
        return Err(format!("\"{id}\" is still an outline: build it first (create_deck phase build)."));
    }
    Ok(deck)
}

fn update_slide(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let mut deck = built_deck(id)?;
    let slides = deck["slides"].as_array().cloned().unwrap_or_default();
    let index = match args.get("slide") {
        Some(Value::Number(n)) => n.as_u64().map(|n| n as usize),
        Some(Value::String(s)) => slides.iter().position(|x| x["id"] == s.as_str()).map(|i| i + 1),
        _ => None,
    }
    .filter(|n| *n <= slides.len())
    .ok_or_else(|| format!("slide must be a number 1-{} or a slide id", slides.len()))?;
    let mut slides = slides;
    let mut errors = Vec::new();
    let what = if let Some(new) = opt(args, "insert") {
        let slide = check_slide(new, "insert", &mut errors);
        slides.insert(index, slide);
        format!("inserted after slide {index}")
    } else if args.get("remove").and_then(Value::as_bool) == Some(true) {
        if index == 0 || slides.len() == 1 {
            return Err("pick an existing slide to remove; a deck keeps at least one slide".into());
        }
        slides.remove(index - 1);
        format!("slide {index} removed")
    } else {
        let set = opt(args, "set").and_then(Value::as_object).ok_or("give set, insert or remove")?;
        if index == 0 {
            return Err("slide numbers start at 1".into());
        }
        let mut merged = slides[index - 1].clone();
        for (k, v) in set {
            merged[k] = v.clone();
        }
        slides[index - 1] = check_slide(&merged, &format!("slide {index}"), &mut errors);
        format!("slide {index} updated")
    };
    if !errors.is_empty() {
        return Err(format!("Invalid slide, fix it and try again:\n{}", errors.join("\n")));
    }
    deck["slides"] = json!(slides);
    let lints = check_slides(&deck)?;
    history::push(id, "replaced by update_slide")?;
    artifact::write_deck(id, &deck)?;
    write_tile(id, &deck)?;
    let mut text = format!("Deck \"{id}\": {what} ({} slides).", slides.len());
    push_lints(&mut text, &lints);
    ok(text)
}

fn get_deck(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !artifact::slug_ok(id) {
        return Err("invalid id".into());
    }
    let deck = artifact::read_deck(id).ok_or_else(|| format!("There is no deck named \"{id}\"."))?;
    ok(serde_json::to_string_pretty(&deck).unwrap_or_default())
}

fn play_deck(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let deck = built_deck(id)?;
    let n = deck["slides"].as_array().map_or(0, Vec::len);
    let start = args.get("slide").and_then(Value::as_u64).filter(|s| (1..=n as u64).contains(s));
    let run = match start {
        Some(s) => format!("/present {id} {s}"),
        None => format!("/present {id}"),
    };
    inbox::offer(&format!("present-{id}"), deck["title"].as_str().unwrap_or(id), vec![json!({ "key": "present", "primary": true, "run": run })])?;
    ok(format!("A PRESENT chip for \"{id}\" is in the tray. The stage opens only when the user presses it."))
}

fn export_deck(args: &Value) -> Outcome {
    let id = arg(args, "id");
    built_deck(id)?;
    let out = match arg(args, "out") {
        "" => expand_home(&format!("~/Documents/{id}.pdf")),
        o => normalize(&expand_home(o)),
    };
    if !is_plain_home_path(&out) || out.extension().map_or(true, |e| e != "pdf") {
        return Err("out must be a .pdf path in your home folder (not in a hidden folder)".into());
    }
    let result = std::process::Command::new("os-proof").arg("deck").arg(id).arg("--pdf").arg(&out).output();
    match result {
        Ok(o) if o.status.success() => ok(format!("Exported \"{id}\" to {}.\n{}", out.display(), String::from_utf8_lossy(&o.stdout).trim())),
        Ok(o) => Err(format!("os-proof failed: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(_) => Err("PDF export needs os-proof, which is not installed on this system yet.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The design guide's example decks are what the tools accept, and they model a clean deck.
    #[test]
    fn example_decks_validate_and_lint_clean() {
        for ex in brief::example_decks() {
            let (outline, build) = (&ex["outline"], &ex["build"]);
            let id = outline["id"].as_str().unwrap();
            assert_eq!(build["id"], outline["id"]);
            let lang = outline["lang"].as_str().unwrap();
            let arc: Vec<&str> = outline["arc"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let outline_slides = outline["slides"].as_array().unwrap();
            assert_eq!(arc.len(), outline_slides.len(), "{id}");
            assert!(arc.iter().all(|l| lang::beat_label(l.split(':').next().unwrap(), lang).is_some()), "{id}: {arc:?}");
            let mut errors = Vec::new();
            let slides: Vec<Value> = build["slides"].as_array().unwrap().iter().enumerate().map(|(i, s)| check_slide(s, &format!("slides[{i}]"), &mut errors)).collect();
            assert!(errors.is_empty(), "{id}: {errors:?}");
            for (o, s) in outline_slides.iter().zip(&slides) {
                assert_eq!(o["move"], s["move"], "{id}");
            }
            let mut deck = json!({ "lang": lang, "signature": outline["signature"], "slides": slides });
            if let Some(f) = outline.get("data_file") {
                deck["data_file"] = f.clone();
            }
            let lints = check_slides(&deck).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(lints.is_empty(), "{id}: {lints:?}");
        }
    }

    #[test]
    fn outline_tile_names_beats_in_the_deck_language() {
        let deck = json!({ "phase": "outline", "lang": "tr", "signature": "giant-number: x",
            "arc": ["hook: a", "tension: b", "evidence: c", "turn: d", "close: e"],
            "slides": [{ "title": "Bir" }, { "title": "İki" }, { "title": "Üç" }, { "title": "Dört" }, { "title": "Beş" }] });
        let items = tile_items(&deck);
        assert_eq!(items, ["01  KANCA · Bir", "02  GERİLİM · İki", "03  KANIT · Üç", "04  DÖNÜŞ · Dört", "05  KAPANIŞ · Beş"]);
        let en = json!({ "phase": "outline", "lang": "en", "arc": ["hook: a"], "slides": [{ "title": "One" }] });
        assert_eq!(tile_items(&en), ["01  HOOK · One"]);
    }
}
